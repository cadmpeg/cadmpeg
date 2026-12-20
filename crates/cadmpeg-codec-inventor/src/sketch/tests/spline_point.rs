// SPDX-License-Identifier: Apache-2.0

use super::*;

fn spline_point_bytes(ordinal: u32, spline: u32, point: u32, mapped: bool) -> Vec<u8> {
    let mut bytes = if mapped {
        let mut bytes = content(ordinal);
        bytes.extend_from_slice(&(-1i32).to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&6u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&spline.to_le_bytes());
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend(list(6, &[]));
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes
    } else {
        constraint_header(ordinal, 0)
    };
    bytes.extend_from_slice(&spline.to_le_bytes());
    bytes.extend_from_slice(&point.to_le_bytes());
    bytes
}

/// The open cubic on the closed square's sketch, plus one spline-point
/// relation. `off_curve` adds a point that is not an endpoint pole.
fn cubic_with_spline_point(off_curve: bool, mapped: bool) -> SketchInventory {
    let (mut inventory, mut sketch) = closed_square_inventory();
    inventory.entities = crate::test_support::sketch_curves::open_cubic_entities()
        .into_iter()
        .map(|entity| {
            located(
                PmDcSketchEntityPayload::clone(&entity),
                entity.kind.record_type_id(),
                entity.identity.record_ordinal,
            )
        })
        .collect();
    let point_index = if off_curve {
        let mut off = PmDcSketchEntityPayload::clone(&inventory.entities[0]);
        let PmDcSketchEntityKind::Point { position, .. } = &mut off.kind else {
            panic!("spline endpoint");
        };
        *position = [real(5.0), real(5.0)];
        inventory.entities.push(located(off, POINT_TYPE, 9));
        10
    } else {
        4
    };
    let payload = parse(
        &spline_point_bytes(11, 8, point_index, mapped),
        |_, source| {
            parse_constraint(SketchConstraintTag::SplinePoint, source, 22).expect("spline point")
        },
    );
    inventory.constraints.push(Located::new(
        payload,
        crate::record_identity::RecordTypeId::from_bytes(super::super::spline::POINT_RELATION_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        11,
    ));
    let mut references = vec![4, 5, 8];
    if off_curve {
        references.push(10);
    }
    references.push(12);
    let (marker, metadata, _) = sketch.entities.clone().into_parts();
    sketch.entities = PmDcReferenceList::new(
        marker,
        metadata,
        references
            .into_iter()
            .map(PmDcReference::from_packed)
            .collect(),
    )
    .expect("cubic member list");
    inventory.sketches[0] = Located::new(
        sketch,
        crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        2,
    );
    inventory
}

fn project_inventory(inventory: &SketchInventory) -> super::super::SketchProjection {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    project(&ctx, inventory, &[]).expect("sketch projection")
}

#[test]
fn a_spline_point_on_the_curve_with_a_map_does_not_count_as_off_curve() {
    let inventory = cubic_with_spline_point(false, true);
    let projected = project_inventory(&inventory);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.native_spline_points, 0);
    assert_eq!(projected.relation_map_native, 1);
    assert_eq!(projected.reads.constraints.len(), 1);
    let relation = &projected.reads.constraints[0].design.relation;
    assert!(matches!(
        relation,
        cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. }
            if kind.as_str() == "inventor:spline_point"
    ));
}

#[test]
fn a_spline_point_on_the_curve_with_empty_maps_is_coincident() {
    let inventory = cubic_with_spline_point(false, false);
    let projected = project_inventory(&inventory);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.native_spline_points, 0);
    assert_eq!(projected.relation_map_native, 0);
    let relation = &projected.reads.constraints[0].design.relation;
    assert!(matches!(
        relation,
        cadmpeg_ir::design::ops::sketch::SketchRelation::Coincident { .. }
    ));
}

#[test]
fn a_spline_point_off_the_curve_counts_while_it_remains() {
    let inventory = cubic_with_spline_point(true, false);
    let projected = project_inventory(&inventory);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.native_spline_points, 1);
    let relation = &projected.reads.constraints[0].design.relation;
    assert!(matches!(
        relation,
        cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. }
            if kind.as_str() == "inventor:spline_point"
    ));
}

#[test]
fn a_spline_point_whose_operands_do_not_resolve_does_not_count() {
    let (mut inventory, _) = closed_square_inventory();
    let payload = parse(&spline_point_bytes(20, 100, 101, false), |_, source| {
        parse_constraint(SketchConstraintTag::SplinePoint, source, 22).expect("spline point")
    });
    inventory.constraints.push(Located::new(
        payload,
        crate::record_identity::RecordTypeId::from_bytes(super::super::spline::POINT_RELATION_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        20,
    ));
    let projected = project_inventory(&inventory);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.native_spline_points, 0);
}

#[test]
fn a_face_exclusion_drops_an_off_curve_spline_point_from_the_count() {
    use crate::sketch::{exclude_face_placed, FacePlacementPayload, FACE_PLACEMENT_TYPE};

    let inventory = cubic_with_spline_point(true, false);
    let mut projected = project_inventory(&inventory);
    assert_eq!(projected.native_spline_points, 1);
    let face = Located::new(
        FacePlacementPayload {
            save_version_major: 22,
            header: inventory.sketches[0].header.clone(),
            transform: PmDcReference::new(1, false).expect("transform reference"),
        },
        crate::record_identity::RecordTypeId::from_bytes(FACE_PLACEMENT_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        30,
    );
    exclude_face_placed(&mut projected, &inventory, &[face]).expect("face exclusion");
    assert!(projected.reads.constraints.is_empty());
    assert_eq!(projected.assembly_face_constraints, 1);
    assert_eq!(projected.native_spline_points, 0);
}
