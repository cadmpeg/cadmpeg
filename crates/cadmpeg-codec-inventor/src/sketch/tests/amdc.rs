// SPDX-License-Identifier: Apache-2.0
//! The assembly's own sketch records of its `AmDc` design segment.

use super::{closed_square_inventory, face_placement};
use crate::record_identity::Located;
use crate::sketch::projection::{parse_link, TYPE as LINK_TYPE};
use crate::sketch::{exclude_face_placed, project, PmDcSketchEntityKind};
use crate::test_support::test_fixtures::{content, parse};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

#[test]
fn a_face_placed_assembly_sketch_stays_native_with_its_members() {
    let (inventory, sketch) = closed_square_inventory();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let mut projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 8);
    let face = |transform_index| face_placement(&sketch.header, transform_index, 11);
    exclude_face_placed(&mut projected, &inventory, &[face(99)]).expect("face exclusion");
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.assembly_face_sketches, 0);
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
    let face = |transform_index| face_placement(&sketch.header, transform_index, 11);
    exclude_face_placed(&mut projected, &inventory, &[face(1)]).expect("face exclusion");
    assert_eq!(projected.unresolved_projection_sources, 0);
    assert_eq!(projected.assembly_face_sketches, 1);
}

#[test]
fn face_placed_partial_sketch_drops_unresolved_and_open_entity_counts() {
    let (mut inventory, sketch) = closed_square_inventory();
    // Make one entity point to an unresolved construction flag so the sketch
    // stays partial (open graph) with unresolved_construction == 1.
    let line = inventory
        .entities
        .iter()
        .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
        .expect("square side");
    inventory.entities[line].edit(|payload| payload.entity_flags = 0x20);
    // Also add an unprojected reference on the sketch so it becomes partial.
    let mut s = inventory.sketches[0].clone();
    s.edit(|payload| {
        let (marker, meta, mut refs) = payload.entities.clone().into_parts();
        refs.push(crate::pmdc::PmDcReference::from_packed(999));
        payload.entities =
            crate::pmdc::PmDcReferenceList::new(marker, meta, refs).expect("entity list");
    });
    inventory.sketches[0] = s;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let mut projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    assert_eq!(projected.unresolved_sketches, 1);
    assert!(!projected.reads.open_entities.is_empty());
    let face = face_placement(&sketch.header, 1, 11);
    exclude_face_placed(&mut projected, &inventory, &[face]).expect("face exclusion");
    assert_eq!(projected.assembly_face_sketches, 1);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_construction, 0);
    assert!(projected.reads.open_entities.is_empty());

    let (mut closed, closed_sketch) = closed_square_inventory();
    let line = closed
        .entities
        .iter()
        .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
        .expect("square side");
    closed.entities[line].edit(|payload| payload.entity_flags = 0x20);
    let mut projected = project(&ctx, &closed, &[]).expect("closed sketch projection");
    assert_eq!(projected.unresolved_construction, 1);
    let face = face_placement(&closed_sketch.header, 1, 11);
    exclude_face_placed(&mut projected, &closed, &[face]).expect("face exclusion");
    assert_eq!(projected.assembly_face_sketches, 1);
    assert_eq!(projected.unresolved_construction, 0);
}
