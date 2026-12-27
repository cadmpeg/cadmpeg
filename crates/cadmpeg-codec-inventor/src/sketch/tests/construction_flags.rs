// SPDX-License-Identifier: Apache-2.0
//! Entity-flag construction state of projected sketch curves.

use super::super::{
    PmDcSketchEntityKind, PmDcSketchEntityPayload, PmDcSketchPayload, SketchInventory,
};
use super::{
    circle_bytes, closed_square_inventory, half_disc_inventory, parse_entity, SketchEntityTag,
};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::{Located, RecordTypeId};
use crate::sketch::{project, SketchProjection as Projected};
use crate::test_support::test_fixtures::parse;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::scalar::FiniteReal;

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

fn is_ellipse(kind: &PmDcSketchEntityKind) -> bool {
    matches!(kind, PmDcSketchEntityKind::Ellipse { .. })
}

fn construction_count(projected: &Projected) -> usize {
    projected
        .reads
        .entities
        .iter()
        .filter(|entity| entity.is_construction())
        .count()
}

#[derive(Debug, PartialEq)]
struct FlagState {
    construction: usize,
    unresolved: usize,
    profiles: usize,
}

const CONSTRUCTION: FlagState = FlagState {
    construction: 1,
    unresolved: 0,
    profiles: 0,
};

const IN_PROFILE: FlagState = FlagState {
    construction: 0,
    unresolved: 0,
    profiles: 1,
};

fn flag_state(projected: &Projected) -> FlagState {
    FlagState {
        construction: construction_count(projected),
        unresolved: projected.unresolved_construction,
        profiles: projected.reads.sketches[0].profiles.len(),
    }
}

#[test]
fn the_line_construction_bit_marks_a_line_as_construction_geometry() {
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
        assert_eq!(flag_state(&projected), CONSTRUCTION, "flags {flags:#x}");
    }
    let projected = project_with_flags(closed_square_inventory().0, is_line, 0x40);
    assert_eq!(flag_state(&projected), IN_PROFILE);
}

#[test]
fn unresolved_flag_bits_keep_a_line_out_of_the_profile_table() {
    let unresolved = FlagState {
        construction: 0,
        unresolved: 1,
        profiles: 0,
    };
    for flags in [0x20, 0x100_0000, 0x200 | 0x20] {
        let projected = project_with_flags(closed_square_inventory().0, is_line, flags);
        assert_eq!(flag_state(&projected), unresolved, "flags {flags:#x}");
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
        let expected = FlagState {
            construction: 0,
            unresolved: usize::from(!resolved),
            profiles: usize::from(resolved),
        };
        assert_eq!(flag_state(&projected), expected, "flags {flags:#x}");
    }
}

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
    let projected = project_with_flags(full_circle_inventory(), is_circle, 0x8_0000 | 0x40);
    assert_eq!(flag_state(&projected), CONSTRUCTION);
}

#[test]
fn a_construction_bit_settles_a_curve_that_also_has_an_unresolved_bit() {
    let line = project_with_flags(
        closed_square_inventory().0,
        is_line,
        0x8_0000 | 0x4_0000 | 0x20,
    );
    assert_eq!(flag_state(&line), CONSTRUCTION);
    let arc = project_with_flags(half_disc_inventory(), is_circle, 0x800 | 0x20);
    assert_eq!(flag_state(&arc), CONSTRUCTION);
}

fn half_ellipse_inventory() -> SketchInventory {
    let mut inventory = half_disc_inventory();
    let index = inventory
        .entities
        .iter()
        .position(|entity| is_circle(&entity.kind))
        .expect("arc entity");
    let mut payload = PmDcSketchEntityPayload::clone(&inventory.entities[index]);
    let PmDcSketchEntityKind::Circle {
        points,
        auxiliary,
        center,
        radius,
        state,
    } = payload.kind
    else {
        panic!("arc entity");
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
    let record_type = RecordTypeId::from_bytes(payload.kind.record_type_id());
    let identity = inventory.entities[index].identity.clone();
    inventory.entities[index] = Located::new(
        payload,
        record_type,
        identity.segment_token.clone(),
        identity.record_ordinal,
    );
    inventory
}

#[test]
fn an_ellipse_with_the_region_bit_bounds_a_profile() {
    for (flags, expected) in [
        (0x40, IN_PROFILE),
        (0x40 | 0x100, IN_PROFILE),
        (0x100 | 0x8_0000, CONSTRUCTION),
    ] {
        let projected = project_with_flags(half_ellipse_inventory(), is_ellipse, flags);
        assert_eq!(flag_state(&projected), expected, "flags {flags:#x}");
    }
    let unresolved = project_with_flags(half_ellipse_inventory(), is_ellipse, 0x200);
    assert_eq!(unresolved.unresolved_construction, 1);
}
