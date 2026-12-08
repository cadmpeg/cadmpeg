// SPDX-License-Identifier: Apache-2.0
//! Circle-center records of a sketch.

use super::super::CIRCLE_CENTER_TYPE;
use super::*;

/// The sketch record ordinal of the square fixture.
const SKETCH_ORDINAL: u32 = 2;
/// The sketch reference that entity records of the square fixture store.
const SKETCH_REFERENCE: u32 = 3;
/// The ordinal of the circle that the fixture adds; its stored center is the
/// square's corner point of ordinal 3, at the origin.
const CIRCLE_ORDINAL: u32 = 11;
/// The ordinal of a second point at the origin.
const TWIN_ORDINAL: u32 = 12;

fn located<T>(value: T, type_id: [u8; 16], ordinal: u32) -> Located<T> {
    Located::new(
        value,
        crate::record_identity::RecordTypeId::from_bytes(type_id),
        cadmpeg_ir::identity_key!("segment"),
        ordinal,
    )
}

/// A circle-center record of `ordinal` that names the circle and the point
/// of ordinal `point`.
fn center_record(ordinal: u32, point: u32) -> PmDcSketchConstraint {
    let mut bytes = constraint_header(ordinal, 0);
    bytes.extend_from_slice(&(0x8000_0000 | (CIRCLE_ORDINAL + 1)).to_le_bytes());
    bytes.extend_from_slice(&(0x8000_0000 | (point + 1)).to_le_bytes());
    let parsed = parse(&bytes, |_, source| {
        parse_constraint(SketchConstraintTag::CircleCenter, source, 22).expect("circle center")
    });
    located(parsed, CIRCLE_CENTER_TYPE, ordinal)
}

#[test]
fn a_circle_center_record_binds_only_the_stored_center_point() {
    let (mut inventory, _) = closed_square_inventory();
    let circle = parse(
        &circle_bytes(CIRCLE_ORDINAL, SKETCH_REFERENCE, [0, 0], 4, 1),
        |_, source| parse_entity(SketchEntityTag::Circle, source, 22).expect("circle"),
    );
    inventory
        .entities
        .push(located(circle, CIRCLE_TYPE, CIRCLE_ORDINAL));
    let twin = parse(
        &point_bytes(TWIN_ORDINAL, SKETCH_REFERENCE, [0.0, 0.0]),
        |_, source| parse_entity(SketchEntityTag::Point, source, 22).expect("point"),
    );
    inventory
        .entities
        .push(located(twin, POINT_TYPE, TWIN_ORDINAL));
    // The stored center, a second point at the center, and a corner point.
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
