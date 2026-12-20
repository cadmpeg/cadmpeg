// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::*;
use crate::sketch::SketchProjection;
use cadmpeg_ir::design::ops::sketch::{Operand, PlanarCurve, SketchRelation};

fn paired_on_square(operands: [u32; 2]) -> SketchInventory {
    let (mut inventory, _) = closed_square_inventory();
    let mut bytes = content_at(3, 25, &[-1, 2500]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for coordinate in [0.0f64, 0.0] {
        bytes.extend_from_slice(&coordinate.to_le_bytes());
    }
    bytes.extend(list(2, &[]));
    bytes.extend(list(2, &[]));
    for value in [2u32, 0x3000_0002, 2, 2, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for scalar in [0.25f64, 0.75] {
        bytes.extend_from_slice(&scalar.to_le_bytes());
    }
    for value in [0x3000_0002u32, 2, 2, 7] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for operand in operands {
        bytes.extend(list(2, &[]));
        bytes.extend_from_slice(&operand.to_le_bytes());
    }
    let point = parse(&bytes, |_, source| {
        parse_entity(SketchEntityTag::Point, source, 25).expect("paired point")
    });
    inventory.entities[0] = located(point, POINT_TYPE, 3);
    inventory
}

fn project_square(inventory: &SketchInventory) -> SketchProjection {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    project(&ctx, inventory, &[]).expect("sketch projection")
}

fn read_id<'a>(projected: &'a SketchProjection, native: &str) -> &'a str {
    projected
        .reads
        .entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some(native))
        .expect("projected entity")
        .id
        .as_str()
}

fn coincident_pairs(projected: &SketchProjection) -> BTreeSet<(String, String)> {
    projected
        .reads
        .constraints
        .iter()
        .filter_map(|constraint| {
            let SketchRelation::Coincident { a, b } = &constraint.design.relation else {
                return None;
            };
            let Operand::Entity(first) = a else {
                return None;
            };
            let Operand::Entity(second) = b else {
                return None;
            };
            assert!(constraint.loss.is_none());
            Some((first.as_str().to_owned(), second.as_str().to_owned()))
        })
        .collect()
}

fn assert_closed_square(projected: &SketchProjection, inventory: &SketchInventory) {
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_entities, 0);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 8);
    assert_eq!(projected.reads.sketches[0].profiles[0].len(), 4);
    let native_point = inventory.entities[0].id();
    let point = projected
        .reads
        .entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some(native_point.as_str()))
        .expect("projected paired point")
        .curve
        .planar
        .as_ref();
    assert!(matches!(
        point,
        Some(PlanarCurve::Point(position)) if position.get() == Point2::new(0.0, 0.0)
    ));
}

#[test]
fn a_paired_point_on_two_lines_is_coincident_with_each() {
    // Scalars 0.25 and 0.75 are not the endpoint parameters 0 and 1.
    let inventory = paired_on_square([0x8000_0008, 0x8000_000b]);
    let projected = project_square(&inventory);
    assert_closed_square(&projected, &inventory);
    assert_eq!(projected.unprojected_paired, 0);
    assert!(
        super::super::point_tail::paired_association_loss(projected.unprojected_paired).is_none()
    );
    let point = read_id(&projected, inventory.entities[0].id().as_str());
    let bottom = read_id(&projected, inventory.entities[4].id().as_str());
    let left = read_id(&projected, inventory.entities[7].id().as_str());
    assert_eq!(
        coincident_pairs(&projected),
        BTreeSet::from([
            (point.to_owned(), bottom.to_owned()),
            (point.to_owned(), left.to_owned()),
        ])
    );
    let record = inventory.entities[0].id();
    assert!(projected.reads.constraints.iter().all(|constraint| {
        constraint
            .design
            .native_ref
            .as_ref()
            .is_some_and(|id| id.as_str() == record)
    }));
}

#[test]
fn a_paired_point_off_its_lines_stays_native() {
    let inventory = paired_on_square([0x8000_0009, 0x8000_000a]);
    let projected = project_square(&inventory);
    assert_closed_square(&projected, &inventory);
    assert!(projected.reads.constraints.is_empty());
    assert_eq!(projected.unprojected_paired, 1);
    let loss = super::super::point_tail::paired_association_loss(projected.unprojected_paired)
        .expect("unprojected paired association");
    assert_eq!(loss.code.namespace(), "inventor");
    assert_eq!(
        loss.code.local_code(),
        "sketch.paired-association-unprojected"
    );
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    assert!(loss.message.starts_with("1 "));
}

#[test]
fn a_face_exclusion_does_not_recount_paired_points() {
    use crate::record_identity::Located;
    use crate::sketch::{exclude_face_placed, FacePlacementPayload, FACE_PLACEMENT_TYPE};

    let inventory = paired_on_square([0x8000_0008, 0x8000_000b]);
    let mut projected = project_square(&inventory);
    assert_eq!(projected.unprojected_paired, 0);
    assert_eq!(projected.reads.constraints.len(), 2);
    let face = Located::new(
        FacePlacementPayload {
            save_version_major: 22,
            header: inventory.sketches[0].header.clone(),
            transform: PmDcReference::new(1, false).expect("transform reference"),
        },
        crate::record_identity::RecordTypeId::from_bytes(FACE_PLACEMENT_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        11,
    );
    exclude_face_placed(&mut projected, &inventory, &[face]).expect("face exclusion");
    assert!(projected.reads.constraints.is_empty());
    assert_eq!(projected.assembly_face_constraints, 2);
    assert_eq!(projected.unprojected_paired, 0);
}
