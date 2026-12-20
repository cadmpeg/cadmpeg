// SPDX-License-Identifier: Apache-2.0
//! Entity-flag construction state of projected sketch curves.

use super::super::{
    PmDcSketchEntityKind, PmDcSketchEntityPayload, PmDcSketchPayload, SketchInventory,
};
use super::{
    circle_bytes, closed_square_inventory, half_disc_inventory, parse_entity, SketchEntityTag,
};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::Located;
use crate::sketch::{project, SketchProjection as Projected};
use crate::test_support::test_fixtures::parse;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Projects `inventory` after setting the entity flags of its first
/// record that `select` accepts.
fn project_with_flags(
    mut inventory: SketchInventory,
    select: fn(&PmDcSketchEntityKind) -> bool,
    flags: u32,
) -> Projected {
    let index = inventory
        .entities
        .iter()
        .position(|entity| select(&entity.kind))
        .expect("fixture entity");
    let mut payload = PmDcSketchEntityPayload::clone(&inventory.entities[index]);
    payload.entity_flags = flags;
    let identity = inventory.entities[index].identity.clone();
    inventory.entities[index] = Located::new(
        payload,
        identity.type_id.clone(),
        identity.segment_token.clone(),
        identity.record_ordinal,
    );
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    project(&ctx, &inventory, &[]).expect("sketch projection")
}

fn is_line(kind: &PmDcSketchEntityKind) -> bool {
    matches!(kind, PmDcSketchEntityKind::Line { .. })
}

fn is_circle(kind: &PmDcSketchEntityKind) -> bool {
    matches!(kind, PmDcSketchEntityKind::Circle { .. })
}

fn is_point(kind: &PmDcSketchEntityKind) -> bool {
    matches!(kind, PmDcSketchEntityKind::Point { .. })
}

#[test]
fn the_line_construction_bit_marks_a_line_as_construction_geometry() {
    // Each construction bit marks the line on its own.
    for flags in [
        0x8_0000,
        0x8_0000 | 0x40,
        0x8_0000 | 0x8000,
        0x20_0000,
        0x20_0000 | 0x40,
        0x20_0000 | 0x40 | 0x8_0000,
        0x20_0000 | 0x200 | 0x8000,
    ] {
        let projected = project_with_flags(closed_square_inventory().0, is_line, flags);
        let marked = projected
            .reads
            .entities
            .iter()
            .filter(|entity| entity.construction)
            .count();
        assert_eq!(marked, 1, "flags {flags:#x}");
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        // The three remaining sides do not close a loop.
        assert!(projected.reads.sketches[0].profiles.is_empty());
    }
    // The same line without a construction bit bounds the square profile.
    let projected = project_with_flags(closed_square_inventory().0, is_line, 0x40);
    assert!(projected
        .reads
        .entities
        .iter()
        .all(|entity| !entity.construction));
    assert_eq!(projected.unresolved_construction, 0);
    assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
}

#[test]
fn a_construction_line_with_an_unresolved_bit_keeps_the_unresolved_count() {
    let projected = project_with_flags(closed_square_inventory().0, is_line, 0x20_0000 | 0x20);
    assert_eq!(
        projected
            .reads
            .entities
            .iter()
            .filter(|e| e.construction)
            .count(),
        1
    );
    assert_eq!(projected.unresolved_construction, 1);
}

#[test]
fn profile_wire_flag_bits_leave_a_line_in_the_profile_table() {
    for flags in [
        0,
        0x40,
        0x40 | 0x1000 | 0x4_0000,
        0x100,
        0x200,
        0x240,
        0x8000,
        0x8040,
    ] {
        let projected = project_with_flags(closed_square_inventory().0, is_line, flags);
        assert!(projected
            .reads
            .entities
            .iter()
            .all(|entity| !entity.construction));
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        assert_eq!(
            projected.reads.sketches[0].profiles.len(),
            1,
            "flags {flags:#x}"
        );
    }
}

#[test]
fn unresolved_flag_bits_keep_a_line_out_of_the_profile_table() {
    for flags in [0x20, 0x100_0000, 0x200 | 0x20] {
        let projected = project_with_flags(closed_square_inventory().0, is_line, flags);
        assert!(projected
            .reads
            .entities
            .iter()
            .all(|entity| !entity.construction));
        assert_eq!(projected.unresolved_construction, 1, "flags {flags:#x}");
        assert!(
            projected.reads.sketches[0].profiles.is_empty(),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn the_line_circle_construction_bit_marks_a_line_as_construction_geometry() {
    for flags in [0x800, 0x800 | 0x40, 0x800 | 0x40000, 0x800 | 0x100] {
        let projected = project_with_flags(closed_square_inventory().0, is_line, flags);
        assert_eq!(
            projected
                .reads
                .entities
                .iter()
                .filter(|entity| entity.construction)
                .count(),
            1,
            "flags {flags:#x}"
        );
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        assert!(
            projected.reads.sketches[0].profiles.is_empty(),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn the_line_circle_construction_bit_marks_a_circular_arc_as_construction() {
    for flags in [0x800, 0x800 | 0x40] {
        let projected = project_with_flags(half_disc_inventory(), is_circle, flags);
        assert_eq!(
            projected
                .reads
                .entities
                .iter()
                .filter(|entity| entity.construction)
                .count(),
            1,
            "flags {flags:#x}"
        );
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        assert!(
            projected.reads.sketches[0].profiles.is_empty(),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn the_used_region_bit_keeps_a_line_in_the_profile_table() {
    for flags in [0x800_0000, 0x800_0000 | 0x40000, 0x800_0000 | 0x40] {
        let projected = project_with_flags(closed_square_inventory().0, is_line, flags);
        assert!(projected
            .reads
            .entities
            .iter()
            .all(|entity| !entity.construction));
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        assert_eq!(
            projected.reads.sketches[0].profiles.len(),
            1,
            "flags {flags:#x}"
        );
    }
}

#[test]
fn the_used_region_bit_keeps_a_circular_arc_in_the_profile_table() {
    for flags in [0x800_0000, 0x800_0000 | 0x40000] {
        let projected = project_with_flags(half_disc_inventory(), is_circle, flags);
        assert!(projected
            .reads
            .entities
            .iter()
            .all(|entity| !entity.construction));
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        assert_eq!(
            projected.reads.sketches[0].profiles.len(),
            1,
            "flags {flags:#x}"
        );
    }
}

#[test]
fn the_line_only_flag_bits_stay_unresolved_on_a_circular_arc() {
    for (flags, resolved) in [
        (0x100, true),
        (0x200, true),
        (0x200 | 0x40, true),
        (0x8000, false),
        (0x20_0000, false),
    ] {
        let projected = project_with_flags(half_disc_inventory(), is_circle, flags);
        assert!(projected
            .reads
            .entities
            .iter()
            .all(|entity| !entity.construction));
        assert_eq!(
            projected.unresolved_construction,
            usize::from(!resolved),
            "flags {flags:#x}"
        );
        assert_eq!(
            projected.reads.sketches[0].profiles.len(),
            usize::from(resolved),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn the_construction_bit_on_a_point_does_not_mark_construction() {
    let projected = project_with_flags(closed_square_inventory().0, is_point, 0x20_0000);
    assert!(projected
        .reads
        .entities
        .iter()
        .all(|entity| !entity.construction));
    assert_eq!(projected.unresolved_construction, 0);
    assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
}

#[test]
fn the_construction_bit_marks_a_circular_arc_as_construction_geometry() {
    let projected = project_with_flags(half_disc_inventory(), is_circle, 0x8_0000);
    assert_eq!(
        projected
            .reads
            .entities
            .iter()
            .filter(|entity| entity.construction)
            .count(),
        1
    );
    assert_eq!(projected.unresolved_construction, 0);
    // The remaining line does not close a loop.
    assert!(projected.reads.sketches[0].profiles.is_empty());
}

/// A unit full circle about the origin with its center point: the circle
/// alone closes a profile region. The half disc's sketch list names the
/// midpoint constraint at ordinal 8; without that constraint the reference
/// is dropped so the sketch still closes.
fn full_circle_inventory() -> SketchInventory {
    let mut inventory = half_disc_inventory();
    inventory.constraints = Vec::new();
    let mut sketch = PmDcSketchPayload::clone(&inventory.sketches[0]);
    let (marker, metadata, _) = sketch.entities.clone().into_parts();
    let references = [4u32, 5, 6, 7, 8]
        .map(|index| PmDcReference::new(index, false).expect("test reference index fits"));
    sketch.entities = PmDcReferenceList::new(marker, metadata, references.to_vec())
        .expect("full-circle entity list");
    let sketch_identity = inventory.sketches[0].identity.clone();
    inventory.sketches[0] = Located::new(
        sketch,
        sketch_identity.type_id.clone(),
        sketch_identity.segment_token.clone(),
        sketch_identity.record_ordinal,
    );
    let index = inventory
        .entities
        .iter()
        .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Circle { .. }))
        .expect("arc entity");
    let payload = parse(&circle_bytes(7, 3, [0, 0], 4, 1), |_, source| {
        parse_entity(SketchEntityTag::Circle, source, 22).expect("full circle")
    });
    let identity = inventory.entities[index].identity.clone();
    inventory.entities[index] = Located::new(
        payload,
        identity.type_id.clone(),
        identity.segment_token.clone(),
        identity.record_ordinal,
    );
    inventory
}

#[test]
fn a_full_circle_with_the_construction_and_profile_wire_bits_is_construction() {
    // Bit `0x80000` marks a full circle as construction geometry when bit
    // `0x40` is also set. The circle projects as construction geometry and
    // bounds no profile.
    let projected = project_with_flags(full_circle_inventory(), is_circle, 0x8_0000 | 0x40);
    assert_eq!(projected.unresolved_construction, 0);
    assert_eq!(
        projected
            .reads
            .entities
            .iter()
            .filter(|entity| entity.construction)
            .count(),
        1
    );
    assert!(projected.reads.sketches[0].profiles.is_empty());
}

#[test]
fn a_full_circle_with_profile_bits_beside_the_construction_bit_stays_construction() {
    for flags in [0x8_0000 | 0x40 | 0x200, 0x8_0000 | 0x40 | 0x100] {
        let projected = project_with_flags(full_circle_inventory(), is_circle, flags);
        assert_eq!(projected.unresolved_construction, 0, "flags {flags:#x}");
        assert_eq!(
            projected
                .reads
                .entities
                .iter()
                .filter(|entity| entity.construction)
                .count(),
            1,
            "flags {flags:#x}"
        );
        assert!(
            projected.reads.sketches[0].profiles.is_empty(),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn a_full_circle_with_the_copy_construction_bit_is_resolved_construction() {
    // Bit `0x800` marks the full circle as construction geometry together
    // with bits `0x80000` and `0x40`.
    let projected = project_with_flags(full_circle_inventory(), is_circle, 0x8_0000 | 0x40 | 0x800);
    assert_eq!(
        projected
            .reads
            .entities
            .iter()
            .filter(|entity| entity.construction)
            .count(),
        1
    );
    assert_eq!(projected.unresolved_construction, 0);
    assert!(projected.reads.sketches[0].profiles.is_empty());
}

#[test]
fn the_profile_wire_bit_alone_keeps_a_full_circle_in_the_profile_table() {
    let projected = project_with_flags(full_circle_inventory(), is_circle, 0x40);
    assert!(projected
        .reads
        .entities
        .iter()
        .all(|entity| !entity.construction));
    assert_eq!(projected.unresolved_construction, 0);
    assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
}

#[test]
fn the_construction_bit_alone_on_a_full_circle_is_resolved_construction() {
    let projected = project_with_flags(full_circle_inventory(), is_circle, 0x8_0000);
    assert_eq!(
        projected
            .reads
            .entities
            .iter()
            .filter(|entity| entity.construction)
            .count(),
        1
    );
    assert_eq!(projected.unresolved_construction, 0);
    assert!(projected.reads.sketches[0].profiles.is_empty());
}

#[test]
fn the_contradictory_bits_on_an_arc_leave_it_resolved_construction() {
    // The unresolved pair is a full circle; an arc with both bits is an
    // ordinary construction curve.
    let projected = project_with_flags(half_disc_inventory(), is_circle, 0x8_0000 | 0x40);
    assert_eq!(
        projected
            .reads
            .entities
            .iter()
            .filter(|entity| entity.construction)
            .count(),
        1
    );
    assert_eq!(projected.unresolved_construction, 0);
    assert!(projected.reads.sketches[0].profiles.is_empty());
}
