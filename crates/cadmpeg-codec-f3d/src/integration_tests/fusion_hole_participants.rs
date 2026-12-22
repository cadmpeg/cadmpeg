// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a Hole whose participant bodies were changed after
//! the Hole was made.

use serde_json::Value;

use crate::test_support::design_facts::{
    feature, operation, pick_records, resolved_bodies, rows, wire,
};

/// The owner that the record `id` of the geometry list `list` names in `field`.
fn owner<'a>(ir: &'a Value, list: &str, id: &Value, field: &str) -> &'a Value {
    let record = rows(&ir["geometry"][list])
        .iter()
        .find(|record| record["id"] == *id)
        .unwrap_or_else(|| panic!("{list} {id}"));
    &record[field]
}

/// The count of the faces of `body` in the final model.
fn face_count(ir: &Value, body: &str) -> usize {
    rows(&ir["geometry"]["faces"])
        .iter()
        .filter(|face| {
            let region = owner(ir, "shells", &face["shell"], "region");
            owner(ir, "regions", region, "body") == body
        })
        .count()
}

#[test]
fn a_role_0x8_group_names_the_chosen_bodies_of_a_hole() {
    // Fusion: participantBodies = [P1, P2, P3]. The hole goes through P1 (7
    // faces), ends in P2 (8 faces), and does not reach the box P3 (6 faces).
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/hole_participants_edited.f3d"
    ));
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let ir = wire(result.ir());
    let targets = &operation(feature(&ir, "Hole1"), "hole")["targets"];
    assert_eq!(targets["kind"], "selected", "{targets}");
    assert_eq!(targets["at"]["kind"], "input", "{targets}");

    let members = pick_records(targets);
    let mut groups = native
        .design_construction_operand_groups
        .iter()
        .filter(|group| {
            let listed = group.members().iter().map(|member| u64::from(member.value));
            listed.eq(members.iter().flatten().copied())
        });
    let group = groups.next().expect("the group of the targets");
    assert!(groups.next().is_none(), "one group of the targets");
    assert_eq!(
        group.role(),
        crate::records::topology::extrude_selection::DesignOperandRole::BODIES_B
    );

    let faces = resolved_bodies(targets)
        .iter()
        .map(|body| face_count(&ir, body))
        .collect::<Vec<_>>();
    assert_eq!(faces, [7, 8, 6]);
}
