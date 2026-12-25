// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ops::sketch::{AngleSector, RadialMeasure, SketchRelation};
use cadmpeg_ir::design::selection::PrincipalEntity;

use super::{
    relations, Member, Shape, StoredConstraint, CONSTRAINT_DOCUMENT, CONSTRAINT_TYPE_OFFSET,
    CONSTRAINT_TYPE_PREFIX,
};
use crate::native::feature_tree::NamedFields;
use crate::native::{CatiaCatalog, CatiaNative};
use crate::test_support::test_feature_tree::{part, stream_with_catalog, CATALOG};
use crate::test_support::test_product::{linked_identity, prefixed_identity};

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

fn curve(shape: Shape) -> Member {
    Member::Curve(
        cadmpeg_ir::design::ids::SketchEntityId::mint(
            "catia:outer:sketch-entity#0000000000-0000000001".to_owned(),
        )
        .unwrap(),
        shape,
    )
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
fn a_prefixed_ftype_states_the_type_minus_three() {
    let mut payload = vec![FTYPE];
    payload.extend(prefixed_identity(
        CONSTRAINT_DOCUMENT,
        CONSTRAINT_TYPE_PREFIX,
        36 + CONSTRAINT_TYPE_OFFSET,
        0,
    ));
    payload.extend([ELTS, 0x83, 0x81, 0x8a, 0x81, 0x8b, 0x81, 0xfe]);
    assert_eq!(
        read(&payload),
        Some(StoredConstraint {
            kind: 36,
            operands: vec![9, 10],
            value: None,
        })
    );

    let mut wrong_doc = vec![FTYPE];
    wrong_doc.extend(prefixed_identity([7; 16], CONSTRAINT_TYPE_PREFIX, 39, 0));
    wrong_doc.extend([ELTS, 0x82, 0x81, 0x8a, 0x81, 0xfe]);
    assert_eq!(read(&wrong_doc), None);

    let mut wrong_prefix = vec![FTYPE];
    wrong_prefix.extend(prefixed_identity(CONSTRAINT_DOCUMENT, [9; 12], 39, 0));
    wrong_prefix.extend([ELTS, 0x82, 0x81, 0x8a, 0x81, 0xfe]);
    assert_eq!(read(&wrong_prefix), None);

    let mut underflow = vec![FTYPE];
    underflow.extend(prefixed_identity(
        CONSTRAINT_DOCUMENT,
        CONSTRAINT_TYPE_PREFIX,
        2,
        0,
    ));
    underflow.extend([ELTS, 0x82, 0x81, 0x8a, 0x81, 0xfe]);
    assert_eq!(read(&underflow), None);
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
        assert!(
            !relations(kind, &operands, Some(2.0), None).is_empty(),
            "{kind}"
        );
        assert_eq!(relations(kind, &operands, None, None), Vec::new(), "{kind}");
    }
}

#[test]
fn types_forty_nine_and_fifty_take_a_line_and_their_own_axis() {
    let line = curve(Shape::Line);
    let horizontal = Member::Frame(PrincipalEntity::XAxis);
    let vertical = Member::Frame(PrincipalEntity::YAxis);
    assert!(matches!(
        relations(49, &[&line, &horizontal], None, None).as_slice(),
        [SketchRelation::Horizontal { b: None, .. }]
    ));
    assert!(matches!(
        relations(50, &[&vertical, &line], None, None).as_slice(),
        [SketchRelation::Vertical { b: None, .. }]
    ));
    assert_eq!(relations(49, &[&line, &vertical], None, None), Vec::new());
    assert_eq!(relations(50, &[&line, &horizontal], None, None), Vec::new());
    assert_eq!(relations(49, &[&line, &line], None, None), Vec::new());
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
        assert_eq!(
            relations(33, &[&circle, other], Some(2.0), None),
            Vec::new()
        );
        assert_eq!(
            relations(33, &[other, &circle], Some(2.0), None),
            Vec::new()
        );
    }
}

#[test]
fn an_angle_keeps_its_directed_sector() {
    let line = curve(Shape::Line);
    let sector = AngleSector::Directed {
        second_reversed: true,
        clockwise: false,
    };
    let emitted = relations(38, &[&line, &line], Some(45.0), Some(sector.clone()));
    assert!(matches!(
        emitted.as_slice(),
        [SketchRelation::Angle { sector: Some(got), .. }] if *got == sector
    ));
}

#[test]
fn type_thirty_four_on_two_circles_is_concentric_and_equal() {
    let circle = curve(Shape::Circle);
    let emitted = relations(34, &[&circle, &circle], None, None);
    assert!(matches!(
        emitted.as_slice(),
        [
            SketchRelation::Concentric { .. },
            SketchRelation::Equal { members }
        ] if members.len() == 2
    ));
}

#[test]
fn type_thirty_two_fixes_one_operand() {
    for operand in [
        curve(Shape::Point),
        curve(Shape::Line),
        curve(Shape::Circle),
        curve(Shape::Ellipse(false)),
        Member::Frame(PrincipalEntity::Origin),
    ] {
        assert!(matches!(
            relations(32, &[&operand], None, None).as_slice(),
            [SketchRelation::Fixed { .. }]
        ));
    }
}

#[test]
fn ellipse_radii_tangent_and_coincident_follow_axis_order() {
    let (point, line) = (curve(Shape::Point), curve(Shape::Line));
    let (major_first, minor_first) = (curve(Shape::Ellipse(false)), curve(Shape::Ellipse(true)));
    assert!(matches!(
        relations(52, &[&major_first], Some(2.0), None).as_slice(),
        [SketchRelation::Radial {
            measure: RadialMeasure::MinorRadius,
            ..
        }]
    ));
    assert!(matches!(
        relations(53, &[&major_first], Some(3.0), None).as_slice(),
        [SketchRelation::Radial {
            measure: RadialMeasure::MajorRadius,
            ..
        }]
    ));
    assert!(matches!(
        relations(52, &[&minor_first], Some(3.0), None).as_slice(),
        [SketchRelation::Radial {
            measure: RadialMeasure::MajorRadius,
            ..
        }]
    ));
    assert!(matches!(
        relations(53, &[&minor_first], Some(2.0), None).as_slice(),
        [SketchRelation::Radial {
            measure: RadialMeasure::MinorRadius,
            ..
        }]
    ));
    for pair in [
        [&minor_first, &line],
        [&line, &minor_first],
        [&major_first, &line],
    ] {
        assert!(matches!(
            relations(36, &pair, None, None).as_slice(),
            [SketchRelation::Tangent { contact: None, .. }]
        ));
    }
    for pair in [[&point, &minor_first], [&minor_first, &point]] {
        assert!(matches!(
            relations(34, &pair, None, None).as_slice(),
            [SketchRelation::Coincident { .. }]
        ));
    }
}
