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

fn carried<'a>(keys: BTreeMap<&'a str, (Option<&'a str>, &'a str)>) -> OperandKeys<'a> {
    OperandKeys {
        keys,
        inserted: BTreeSet::new(),
    }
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
    let keys = carried(BTreeMap::from([
        (
            "f3d:design:carrier#inserted",
            (None, "native-inserted-guid"),
        ),
        ("f3d:design:carrier#local", (None, "native-local-guid")),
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
fn identity_and_native_key_matches_on_distinct_children_leave_the_path_unconsumed() {
    let outer = occurrence("outer");
    let inserted = occurrence("outer:xref-0-0");
    let mut other = occurrence("outer:other");
    other.native_ref = Some(cadmpeg_ir::ids::Identity::new("f3d:design:carrier#other").unwrap());
    let parents = BTreeMap::from([
        (inserted.id.clone(), outer.id.clone()),
        (other.id.clone(), outer.id.clone()),
    ]);
    let keys = carried(BTreeMap::from([(
        "f3d:design:carrier#other",
        (None, "xref-0-0"),
    )]));
    let path = ["xref-0-0".to_owned()];
    let occurrences = [outer, inserted, other];
    let children = keys.children(&occurrences, &parents);
    let descent = children.descend(&occurrences[0].id, &path);
    assert_eq!(descent.occurrence, &occurrences[0].id);
    assert_eq!(descent.consumed, 0);
    assert_eq!(descent.ambiguous, Some("xref-0-0"));
}

#[test]
fn an_insert_key_yields_to_each_other_placed_record_with_the_same_key() {
    const STREAM: Option<&str> = Some("f3d:Design/BulkStream.dat");
    let placed = |name: &str| {
        let mut placed = occurrence(name);
        placed.native_ref = Some(cadmpeg_ir::ids::Identity::new(format!("f3d:{name}")).unwrap());
        placed
    };
    let rows = [
        ("f3d:local", (STREAM, "KEY")),
        ("f3d:insert", (STREAM, "key")),
        ("f3d:other", (Some("f3d:Other/BulkStream.dat"), "key")),
        ("f3d:twin-a", (STREAM, "twin")),
        ("f3d:twin-b", (STREAM, "twin")),
    ];
    let keys = |occurrences: &[Occurrence]| {
        let keys = OperandKeys {
            keys: BTreeMap::from(rows),
            inserted: BTreeSet::from(["f3d:insert", "f3d:other", "f3d:twin-a", "f3d:twin-b"]),
        }
        .among(occurrences);
        rows.map(|(id, _)| (keys.key(id).is_some(), keys.is_inserted(id)))
    };
    let all = ["local", "insert", "other", "twin-a", "twin-b"].map(placed);
    assert_eq!(
        keys(&all),
        [
            (true, false),
            (false, false),
            (true, true),
            (false, false),
            (false, false),
        ]
    );
    assert_eq!(
        keys(&["insert", "insert", "twin-a"].map(placed)),
        [
            (true, false),
            (true, true),
            (true, true),
            (true, true),
            (true, true),
        ]
    );
}
