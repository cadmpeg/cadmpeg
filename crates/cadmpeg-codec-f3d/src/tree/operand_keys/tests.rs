// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::ids::ProductDefinitionId;

fn occurrence(name: &str) -> Occurrence {
    Occurrence::new(
        OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap(),
        ProductDefinitionId::mint("f3d:model:product-definition#part").unwrap(),
        None,
    )
}

#[test]
fn inserted_document_path_reaches_the_nested_occurrence_then_its_native_child() {
    let outer = occurrence("outer");
    let mut inserted = occurrence("outer:xref-0-0");
    inserted.native_ref =
        Some(cadmpeg_ir::ids::Identity::new("f3d:design:carrier#inserted").unwrap());
    let mut local = occurrence("outer:xref-0-0:local");
    local.native_ref = Some(cadmpeg_ir::ids::Identity::new("f3d:design:carrier#local").unwrap());
    let parents = BTreeMap::from([
        (inserted.id.clone(), outer.id.clone()),
        (local.id.clone(), inserted.id.clone()),
    ]);
    let keys = OperandKeys(BTreeMap::from([
        ("f3d:design:carrier#inserted", "native-inserted-guid"),
        ("f3d:design:carrier#local", "native-local-guid"),
    ]));
    let path = ["XREF-0-0", "NATIVE-LOCAL-GUID", "face"].map(String::from);
    let occurrences = [outer, inserted, local];
    let children = keys.children(&occurrences, &parents);
    let descent = children.descend(&occurrences[0].id, &path);
    assert_eq!(descent.occurrence, &occurrences[2].id);
    assert_eq!(descent.consumed, 2);
    assert_eq!(descent.ambiguous, None);
}

#[test]
fn identity_segment_matches_without_a_native_reference_and_only_below_the_parent() {
    let outer = occurrence("outer");
    let inserted = occurrence("outer:xref-0-0");
    let other = occurrence("other:xref-0-0");
    let parents = BTreeMap::from([(inserted.id.clone(), outer.id.clone())]);
    let path = ["xref-0-0".to_owned()];
    let occurrences = [outer, inserted, other];
    let children = OperandKeys::new(&[], &[], &[]).children(&occurrences, &parents);
    let descent = children.descend(&occurrences[0].id, &path);
    assert_eq!(descent.occurrence, &occurrences[1].id);
    assert_eq!(descent.consumed, 1);
}

#[test]
fn identity_and_native_key_matches_on_distinct_children_leave_the_path_unconsumed() {
    let outer = occurrence("outer");
    let inserted = occurrence("outer:xref-0-0");
    let mut other = occurrence("outer:other");
    other.native_ref = Some(cadmpeg_ir::ids::Identity::new("f3d:design:carrier#other").unwrap());
    let parents = BTreeMap::from([
        (inserted.id.clone(), outer.id.clone()),
        (other.id.clone(), outer.id.clone()),
    ]);
    let keys = OperandKeys(BTreeMap::from([("f3d:design:carrier#other", "xref-0-0")]));
    let path = ["xref-0-0".to_owned()];
    let occurrences = [outer, inserted, other];
    let children = keys.children(&occurrences, &parents);
    let descent = children.descend(&occurrences[0].id, &path);
    assert_eq!(descent.occurrence, &occurrences[0].id);
    assert_eq!(descent.consumed, 0);
    assert_eq!(descent.ambiguous, Some("xref-0-0"));
}

#[test]
fn one_child_with_the_same_key_twice_is_not_ambiguous() {
    let outer = occurrence("outer");
    let mut child = occurrence("outer:key");
    child.native_ref = Some(cadmpeg_ir::ids::Identity::new("f3d:design:carrier#child").unwrap());
    let parents = BTreeMap::from([(child.id.clone(), outer.id.clone())]);
    let keys = OperandKeys(BTreeMap::from([("f3d:design:carrier#child", "KEY")]));
    let occurrences = [outer, child];
    let children = keys.children(&occurrences, &parents);
    assert_eq!(
        children.step(&occurrences[0].id, "Key"),
        Some(Named::Child(&occurrences[1].id))
    );
    assert!(!children.has_children(&occurrences[1].id));
}
