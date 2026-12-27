// SPDX-License-Identifier: Apache-2.0
//! Circle-center records of a sketch.

use super::super::CIRCLE_CENTER_TYPE;
use super::*;
use crate::test_support::located;

const SKETCH_ORDINAL: u32 = 2;
const SKETCH_REFERENCE: u32 = 3;
const CIRCLE_ORDINAL: u32 = 11;
const TWIN_ORDINAL: u32 = 12;

fn center_record(ordinal: u32, point: u32) -> PmDcSketchConstraint {
    let mut bytes = constraint_header(ordinal, 0);
    bytes.extend_from_slice(&(0x8000_0000 | (CIRCLE_ORDINAL + 1)).to_le_bytes());
    bytes.extend_from_slice(&(0x8000_0000 | (point + 1)).to_le_bytes());
    let parsed = parse(&bytes, |_, source| {
        parse_constraint(SketchConstraintTag::CircleCenter, source, 22).expect("circle center")
    });
    located(parsed, CIRCLE_CENTER_TYPE, ordinal)
}

fn stored_circle() -> PmDcSketchEntityPayload {
    parse(
        &circle_bytes(CIRCLE_ORDINAL, SKETCH_REFERENCE, [0, 0], 4, 1),
        |_, source| parse_entity(SketchEntityTag::Circle, source, 22).expect("circle"),
    )
}

fn stored_ellipse() -> PmDcSketchEntityPayload {
    let mut payload = stored_circle();
    let PmDcSketchEntityKind::Circle {
        points,
        auxiliary,
        center,
        radius,
        state,
    } = payload.kind
    else {
        panic!("circle entity");
    };
    payload.kind = PmDcSketchEntityKind::Ellipse {
        points,
        auxiliary,
        center,
        major_direction: [FiniteReal::ONE, FiniteReal::ZERO],
        major_radius: radius,
        minor_radius: radius,
        state,
    };
    payload
}

#[test]
fn a_circle_center_record_binds_only_the_stored_center_point() {
    for curve in [stored_circle(), stored_ellipse()] {
        assert_binds_only_the_stored_center(curve);
    }
}

fn assert_binds_only_the_stored_center(curve: PmDcSketchEntityPayload) {
    let (mut inventory, _) = closed_square_inventory();
    let curve_type = curve.kind.record_type_id();
    inventory
        .entities
        .push(located(curve, curve_type, CIRCLE_ORDINAL));
    let twin = parse(
        &point_bytes(TWIN_ORDINAL, SKETCH_REFERENCE, [0.0, 0.0]),
        |_, source| parse_entity(SketchEntityTag::Point, source, 22).expect("point"),
    );
    inventory
        .entities
        .push(located(twin, POINT_TYPE, TWIN_ORDINAL));
    for (ordinal, point) in [(13, 3), (14, TWIN_ORDINAL), (15, 4)] {
        inventory.constraints.push(center_record(ordinal, point));
    }
    let mut sketch = PmDcSketchPayload::clone(&inventory.sketches[0]);
    let (marker, metadata, mut references) = sketch.entities.into_parts();
    references.extend(
        [CIRCLE_ORDINAL, TWIN_ORDINAL, 13, 14, 15]
            .map(|ordinal| PmDcReference::from_packed(ordinal + 1)),
    );
    sketch.entities = PmDcReferenceList::new(marker, metadata, references).expect("member list");
    inventory.sketches[0] = located(sketch, SKETCH_TYPE, SKETCH_ORDINAL);

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    let entity = |ordinal: u32| {
        projected
            .reads
            .entities
            .iter()
            .find(|entity| {
                entity
                    .native_ref
                    .as_deref()
                    .is_some_and(|native| native.ends_with(&format!("-{ordinal}")))
            })
            .map(|entity| entity.id.clone())
            .expect("entity")
    };
    let center = |ordinal: u32| {
        projected
            .reads
            .constraints
            .iter()
            .find(|constraint| {
                constraint
                    .design
                    .id
                    .as_str()
                    .ends_with(&format!("-{ordinal}"))
            })
            .expect("circle-center record")
            .center
            .clone()
    };
    assert_eq!(
        center(13),
        Some(crate::sketch::read::CenterBinding {
            curve: entity(CIRCLE_ORDINAL),
            point: entity(3),
        })
    );
    assert_eq!(center(14), None);
    assert_eq!(center(15), None);
}

#[test]
fn a_circle_center_record_between_concentric_circles_projects_as_concentric() {
    use cadmpeg_ir::design::ops::sketch::{Operand, SketchRelation};

    let (mut inventory, _) = closed_square_inventory();
    let first_circle = parse(
        &circle_bytes(CIRCLE_ORDINAL, SKETCH_REFERENCE, [0, 0], 4, 1),
        |_, source| parse_entity(SketchEntityTag::Circle, source, 22).expect("circle"),
    );
    let second_circle = parse(
        &circle_bytes(12, SKETCH_REFERENCE, [0, 0], 4, 1),
        |_, source| parse_entity(SketchEntityTag::Circle, source, 22).expect("circle"),
    );
    let offset_circle = parse(
        &circle_bytes(13, SKETCH_REFERENCE, [0, 0], 5, 1),
        |_, source| parse_entity(SketchEntityTag::Circle, source, 22).expect("circle"),
    );
    inventory
        .entities
        .push(located(first_circle, CIRCLE_TYPE, CIRCLE_ORDINAL));
    inventory
        .entities
        .push(located(second_circle, CIRCLE_TYPE, 12));
    inventory
        .entities
        .push(located(offset_circle, CIRCLE_TYPE, 13));
    inventory.constraints.push(center_record(14, 12));
    inventory.constraints.push(center_record(15, 13));
    let mut sketch = PmDcSketchPayload::clone(&inventory.sketches[0]);
    let (marker, metadata, mut references) = sketch.entities.into_parts();
    references.extend([CIRCLE_ORDINAL, 12, 13, 14, 15].map(|o| PmDcReference::from_packed(o + 1)));
    sketch.entities = PmDcReferenceList::new(marker, metadata, references).expect("member list");
    inventory.sketches[0] = located(sketch, SKETCH_TYPE, SKETCH_ORDINAL);

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    let constraint = |ordinal: u32| {
        projected
            .reads
            .constraints
            .iter()
            .find(|c| c.design.id.as_str().ends_with(&format!("-{ordinal}")))
            .expect("constraint")
    };
    let concentric = constraint(14);
    assert!(concentric.loss.is_none());
    assert!(matches!(
        &concentric.design.relation,
        SketchRelation::Concentric {
            a: Operand::Entity(_),
            b: Operand::Entity(_),
        }
    ));
    let non_concentric = constraint(15);
    assert!(non_concentric.loss.is_some());
    assert!(matches!(
        &non_concentric.design.relation,
        SketchRelation::Native { kind, .. } if kind.as_str() == "inventor:circle_center_alignment"
    ));
}
