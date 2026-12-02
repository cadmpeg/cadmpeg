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
    let mut selected = outer.id.clone();
    let mut path = vec!["XREF-0-0".into(), "NATIVE-LOCAL-GUID".into(), "face".into()];
    let expected = local.id.clone();
    keys.descend(
        &[outer, inserted, local],
        &parents,
        &mut selected,
        &mut path,
    );
    assert_eq!(selected, expected);
    assert_eq!(path, ["face"]);
}

#[test]
fn identity_segment_matches_without_a_native_reference_and_only_below_the_parent() {
    let outer = occurrence("outer");
    let inserted = occurrence("outer:xref-0-0");
    let other = occurrence("other:xref-0-0");
    let parents = BTreeMap::from([(inserted.id.clone(), outer.id.clone())]);
    let mut selected = outer.id.clone();
    let mut path = vec!["xref-0-0".into()];
    let expected = inserted.id.clone();
    OperandKeys::new(&[], &[], &[]).descend(
        &[outer, inserted, other],
        &parents,
        &mut selected,
        &mut path,
    );
    assert_eq!(selected, expected);
    assert!(path.is_empty());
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
    let mut selected = outer.id.clone();
    let expected = selected.clone();
    let mut path = vec!["xref-0-0".into()];
    keys.descend(
        &[outer, inserted, other],
        &parents,
        &mut selected,
        &mut path,
    );
    assert_eq!(selected, expected);
    assert_eq!(path, ["xref-0-0"]);
}
