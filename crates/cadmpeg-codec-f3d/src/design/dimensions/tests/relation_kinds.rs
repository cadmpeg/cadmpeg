// SPDX-License-Identifier: Apache-2.0
use crate::design::dimensions::relation_kind_name;
use crate::records::sketch_relations::SketchRelation;
use crate::test_support::sketch_relations::memberless_relation;

fn relation(state: u64) -> SketchRelation {
    memberless_relation("f3d:test:sketch-relation#1", 1, state)
}

#[test]
fn relation_kind_text_preserves_order() {
    assert_eq!(
        relation_kind_name(&relation(0x8000_0000_0000_0011)),
        "coincident+parallel+unknown_bits"
    );
}

#[test]
fn relation_kind_names_single_kinds() {
    assert_eq!(relation_kind_name(&relation(0)), "coincident");
    assert_eq!(
        crate::design::relation_kinds::sole_constraint_kind(&relation(0)),
        Some(crate::records::sketch_relations::SketchConstraintKind::Coincident)
    );
    assert!(crate::design::relation_kinds::sole_constraint_kind(&relation(0x11)).is_none());
    assert!(crate::design::relation_kinds::sole_constraint_kind(&relation(1u64 << 63)).is_none());
}
