// SPDX-License-Identifier: Apache-2.0
//! Text member records of a sketch.

use super::closed_square_inventory;
use super::projection;
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::Located;
use crate::sketch::text::TextMember;
use crate::sketch::{SketchInventory, SKETCH_TYPE};
/// Ordinal of the listed text record; the square uses ordinals below it.
const TEXT_ORDINAL: u32 = 30;

/// Lists a record of `ordinal` in the sketch.
pub(super) fn list_member(inventory: &mut SketchInventory, ordinal: u32) {
    let sketch = &inventory.sketches[0];
    let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
    references
        .push(PmDcReference::new(ordinal + 1, false).expect("test reference index fits 31 bits"));
    let mut payload = (**sketch).clone();
    payload.entities =
        PmDcReferenceList::new(marker, metadata, references).expect("extended entity list");
    inventory.sketches[0] = Located::new(
        payload,
        crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        2,
    );
}

fn text_member(ordinal: u32) -> TextMember {
    TextMember {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: ordinal,
        box_member: None,
        role_failures: Vec::new(),
    }
}

#[test]
fn a_listed_text_member_does_not_keep_its_sketch_open() {
    let (mut inventory, _) = closed_square_inventory();
    list_member(&mut inventory, TEXT_ORDINAL);
    inventory.text_members.push(text_member(TEXT_ORDINAL));
    let projected = projection(&inventory);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 8);
    assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
}

#[test]
fn a_text_member_at_another_ordinal_does_not_close_the_sketch() {
    let (mut inventory, _) = closed_square_inventory();
    list_member(&mut inventory, TEXT_ORDINAL);
    inventory.text_members.push(text_member(TEXT_ORDINAL + 1));
    let projected = projection(&inventory);
    assert!(projected.reads.sketches.is_empty());
}
