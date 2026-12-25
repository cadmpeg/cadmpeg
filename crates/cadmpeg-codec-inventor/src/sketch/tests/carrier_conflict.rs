// SPDX-License-Identifier: Apache-2.0
//! Construction lines whose stored carrier and endpoints disagree.

use super::projection;
use super::{closed_square_inventory, real};
use crate::sketch::{PmDcSketchEntityKind, SketchInventory};
const CONSTRUCTION_FLAG: u32 = 0x8_0000;
const PROFILE_FLAG: u32 = 0x40;
/// Native reference of the first square side.
const FIRST_SIDE: &str = "inventor:pmdc:sketch-entity#segment-7";

/// Sets the flags of the first square side and, when `skew` is true, turns
/// its carrier direction 45 degrees away from the side.
fn edit_first_side(inventory: &mut SketchInventory, flags: u32, skew: bool) {
    let index = inventory
        .entities
        .iter()
        .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
        .expect("square side");
    inventory.entities[index].edit(|payload| {
        payload.entity_flags = flags;
        if skew {
            let PmDcSketchEntityKind::Line { direction, .. } = &mut payload.kind else {
                panic!("square side")
            };
            *direction = [real(1.0), real(1.0)];
        }
    });
}

#[test]
fn an_inconsistent_construction_line_stays_native_and_the_sketch_closes() {
    let (mut inventory, _) = closed_square_inventory();
    edit_first_side(&mut inventory, CONSTRUCTION_FLAG, true);
    let projected = projection(&inventory);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.native_carrier_conflicts, 1);
    assert_eq!(projected.unresolved_entities, 1);
    // Four points and three sides; the line has no neutral geometry.
    assert_eq!(projected.reads.entities.len(), 7);
    assert!(projected
        .reads
        .entities
        .iter()
        .all(|entity| entity.native_ref.as_deref() != Some(FIRST_SIDE)));
    // The construction line bounds no profile, and three sides close none.
    assert!(projected.reads.sketches[0].profiles.is_empty());
}

#[test]
fn a_parallel_endpoint_inside_kernel_tolerance_lies_on_the_carrier() {
    // Span 2 cm, offset 1e-8 cm. The scale-free ratio is 5e-9.
    assert!(super::super::line_carrier_matches(
        [0.0, 1.0e-8],
        [1.0, 0.0],
        [0.0, 0.0],
        [2.0, 0.0],
    ));
    assert!(!super::super::line_carrier_matches(
        [0.0, 1.0e-4],
        [1.0, 0.0],
        [0.0, 0.0],
        [2.0, 0.0],
    ));
    // A right angle stays a disagreement when the segment is shorter than
    // the kernel tolerance.
    assert!(!super::super::line_carrier_matches(
        [0.0, 0.0],
        [1.0, 0.0],
        [0.0, 0.0],
        [0.0, 1.0e-8],
    ));
    // A parallel copy displaced by its own length stays a disagreement when
    // the whole figure is smaller than the kernel tolerance.
    assert!(!super::super::line_carrier_matches(
        [0.0, 0.0],
        [5.0e-11, 0.0],
        [0.0, 5.0e-11],
        [5.0e-11, 5.0e-11],
    ));
}

#[test]
fn an_inconsistent_line_without_a_construction_bit_keeps_the_sketch_open() {
    let (mut inventory, _) = closed_square_inventory();
    edit_first_side(&mut inventory, PROFILE_FLAG, true);
    let projected = projection(&inventory);
    assert!(projected.reads.sketches.is_empty());
    assert!(projected.reads.entities.is_empty());
    assert_eq!(projected.native_carrier_conflicts, 0);
}
