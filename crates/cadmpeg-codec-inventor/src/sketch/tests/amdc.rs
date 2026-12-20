// SPDX-License-Identifier: Apache-2.0
//! The assembly's own sketch records of its `AmDc` design segment.

use super::closed_square_inventory;
use crate::container::InventorContainer;
use crate::pmdc::PmDcReference;
use crate::record_identity::Located;
use crate::sketch::projection::{parse_link, TYPE as LINK_TYPE};
use crate::sketch::{
    exclude_face_placed, inventory, parse_face_placement, project, FacePlacementPayload,
    PmDcSketchEntityKind, SketchInventory, FACE_PLACEMENT_TYPE, SKETCH_TYPE,
};
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, content, parse, primary_envelope_fixture_with_amdc_design_version,
    primary_envelope_fixture_with_design_version,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

/// A version-15 sketch payload: the 22-byte state content header, the
/// state, the count value, an empty entity list, the transform and
/// direction references, and the two values.
fn version_15_sketch_payload() -> Vec<u8> {
    let mut payload = vec![0_u8; 22];
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&8u16.to_le_bytes());
    payload.extend_from_slice(&0x3000u16.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&[0; 8]);
    payload
}

fn inventory_of_segment_at_version(
    amdc: bool,
    design_version: u8,
) -> Result<SketchInventory, CodecError> {
    let kernel = acis_sphere_kernel_stream(21_800);
    let records = [(SKETCH_TYPE, version_15_sketch_payload())];
    let bytes = if amdc {
        primary_envelope_fixture_with_amdc_design_version(&kernel, &records, design_version)
    } else {
        primary_envelope_fixture_with_design_version(&kernel, &records, design_version)
    };
    let arena = DecodeArena::new();
    let (ctx, source) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("envelope view");
    let container = InventorContainer::open(&ctx, source).expect("framed envelope");
    inventory(&ctx, &container.rse)
}

#[test]
fn amdc_segment_reads_its_sketch_records() {
    let admitted = inventory_of_segment_at_version(true, 15).expect("assembly inventory");
    assert_eq!(admitted.sketches.len(), 1);
    assert!(admitted.issues.is_empty());
    let part = inventory_of_segment_at_version(false, 15).expect("part inventory");
    assert_eq!(part.sketches.len(), 1);
    assert!(part.issues.is_empty());
}

#[test]
fn amdc_segment_of_a_class_offset_major_is_not_read() {
    // The AmDc segment keeps its stored bytes at this major, so the record
    // is framed and only the segment gate keeps it unread.
    let admitted = inventory_of_segment_at_version(true, 12).expect("assembly inventory");
    assert!(admitted.sketches.is_empty());
    assert!(admitted.issues.is_empty());
}

#[test]
fn face_placement_reads_its_transform_reference() {
    let mut bytes = content(0);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    let placement = parse(&bytes, |_, source| {
        parse_face_placement(source, 22).expect("face placement")
    });
    assert_eq!(placement.transform.index(), 7);
}

#[test]
fn a_face_placed_assembly_sketch_stays_native_with_its_members() {
    let (inventory, sketch) = closed_square_inventory();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let mut projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 8);
    let face = |transform_index: u32| {
        Located::new(
            FacePlacementPayload {
                save_version_major: 22,
                header: sketch.header.clone(),
                transform: PmDcReference::new(transform_index, false)
                    .expect("test reference index fits 31 bits"),
            },
            crate::record_identity::RecordTypeId::from_bytes(FACE_PLACEMENT_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            11,
        )
    };
    // A face placement that names no sketch's transform excludes nothing.
    exclude_face_placed(&mut projected, &inventory, &[face(99)]).expect("face exclusion");
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.assembly_face_sketches, 0);
    // The transform record sits at ordinal 0, so reference index 1 names it.
    exclude_face_placed(&mut projected, &inventory, &[face(1)]).expect("face exclusion");
    assert!(projected.reads.sketches.is_empty());
    assert!(projected.reads.entities.is_empty());
    assert_eq!(projected.assembly_face_sketches, 1);
    assert_eq!(projected.assembly_face_entities, 8);
    assert_eq!(projected.assembly_face_constraints, 0);
}

#[test]
fn a_face_placed_sketchs_projection_link_stays_native_with_the_sketch() {
    let (mut inventory, sketch) = closed_square_inventory();
    // A projection link on the first square side names an edge item the
    // segment does not hold, so the side's source edge does not resolve.
    let side = inventory
        .entities
        .iter()
        .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
        .expect("square side");
    let ordinal = inventory.entities[side].identity.record_ordinal;
    let mut link_bytes = content(20);
    link_bytes.extend_from_slice(&3u32.to_le_bytes());
    for reference in [ordinal + 1, 1, 99] {
        link_bytes.extend_from_slice(&(0x8000_0000 | reference).to_le_bytes());
    }
    link_bytes.extend_from_slice(&23u16.to_le_bytes());
    let link = parse(&link_bytes, |_, source| {
        parse_link(source, 22).expect("projection link")
    });
    inventory.projection_links.push(Located::new(
        link,
        crate::record_identity::RecordTypeId::from_bytes(LINK_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        20,
    ));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let mut projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    assert_eq!(projected.unresolved_projection_sources, 1);
    let face = |transform_index: u32| {
        Located::new(
            FacePlacementPayload {
                save_version_major: 22,
                header: sketch.header.clone(),
                transform: PmDcReference::new(transform_index, false)
                    .expect("test reference index fits 31 bits"),
            },
            crate::record_identity::RecordTypeId::from_bytes(FACE_PLACEMENT_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            11,
        )
    };
    exclude_face_placed(&mut projected, &inventory, &[face(1)]).expect("face exclusion");
    assert_eq!(projected.unresolved_projection_sources, 0);
    assert_eq!(projected.assembly_face_sketches, 1);
}
