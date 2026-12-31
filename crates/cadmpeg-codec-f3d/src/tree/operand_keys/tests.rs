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
        yielding: BTreeSet::new(),
        members: BTreeMap::new(),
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

const STREAM: &str = "f3d:Design/BulkStream.dat";
const KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";
const OWN: &str = "11111111-2222-3333-4444-555555555555";
const ROLE: &str = crate::test_support::KEYED_INSERT_ROLE;

fn insert(record: u32, carrier: u32, yields: bool) -> DesignParameterScope {
    crate::test_support::keyed_insert(STREAM, (record, carrier), KEY, yields)
}

fn reference(own: Option<&str>) -> XrefReference {
    let mut reference: XrefReference =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "f3d:xref:reference#0", "ordinal": 0,
            "from": "root.f3d", "relative_path": "part.f3d",
            "neutron_role": ROLE, "neutron_data": "",
            "placement_source": {"stream": STREAM, "carrier_record_index": 7}
        }))
        .unwrap();
    reference.placement_source.as_mut().unwrap().occurrence_guid =
        own.map(|own| own.to_owned().try_into().unwrap());
    reference.transform = Some(
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    reference
}

#[test]
fn a_yielding_key_gives_way_to_each_other_placed_record_of_its_document() {
    const KEPT: (bool, bool) = (true, true);
    const GONE: (bool, bool) = (false, false);
    let placed = |name: &str| {
        let mut placed = occurrence(name);
        placed.native_ref =
            Some(cadmpeg_ir::ids::Identity::new(format!("f3d:record:key#{name}")).unwrap());
        placed
    };
    let stream = Some(STREAM);
    let rows = [
        ("f3d:record:key#local", (stream, "KEY")),
        ("f3d:record:key#insert", (stream, "key")),
        (
            "f3d:record:key#beside",
            (Some("f3d:Other/BulkStream.dat"), "key"),
        ),
        (
            "f3d:record:key#member",
            (Some("f3d:part@Design/BulkStream.dat"), "key"),
        ),
        ("f3d:record:key#twin-a", (stream, "twin")),
        ("f3d:record:key#twin-b", (stream, "twin")),
        ("f3d:record:key#settled-a", (stream, "settled")),
        ("f3d:record:key#settled-b", (stream, "settled")),
    ];
    let yielding = BTreeSet::from([
        "f3d:record:key#insert",
        "f3d:record:key#beside",
        "f3d:record:key#member",
        "f3d:record:key#twin-a",
        "f3d:record:key#twin-b",
    ]);
    let keyed = |occurrences: &[Occurrence]| {
        let mut inserted = yielding.clone();
        inserted.extend(["f3d:record:key#settled-a", "f3d:record:key#settled-b"]);
        let keys = OperandKeys {
            keys: BTreeMap::from(rows),
            inserted,
            yielding: yielding.clone(),
            members: BTreeMap::new(),
        }
        .among(occurrences);
        rows.map(|(id, _)| (keys.key(id).is_some(), keys.is_inserted(id)))
    };
    let all = rows.map(|(id, _)| placed(id.strip_prefix("f3d:record:key#").unwrap()));
    assert_eq!(
        keyed(&all),
        [(true, false), GONE, GONE, KEPT, GONE, GONE, KEPT, KEPT]
    );
    assert_eq!(
        keyed(&["insert", "insert", "twin-a"].map(placed)),
        [(true, false), KEPT, KEPT, KEPT, KEPT, KEPT, KEPT, KEPT]
    );
}

#[test]
fn an_attributed_insert_keeps_its_key_and_another_insert_yields_it() {
    let own = reference(Some(KEY));
    for (yields, expected) in [(false, Some(KEY)), (true, None)] {
        let scopes = [insert(100, 9, yields)];
        let keys = OperandKeys::new(&[], std::slice::from_ref(&own), &scopes);
        assert_eq!(keys.key(&scopes[0].id), expected);
        assert_eq!(keys.key(&own.id), Some(KEY));
    }
    let twins = [insert(100, 8, false), insert(200, 9, false)];
    let placed = twins.each_ref().map(|scope| {
        let mut placed = occurrence(&scope.record_index.to_string());
        placed.native_ref = Some(cadmpeg_ir::ids::Identity::new(scope.id.clone()).unwrap());
        placed
    });
    let keys = OperandKeys::new(&[], &[], &twins).among(&placed);
    assert!(twins.iter().all(|scope| keys.key(&scope.id) == Some(KEY)));
}

#[test]
fn a_reference_takes_the_key_of_its_insert_only_without_a_key_of_its_own() {
    for (own, yields, key, settled) in [
        (None, true, KEY, None),
        (None, false, KEY, Some(KEY)),
        (Some(OWN), true, OWN, Some(OWN)),
        (Some(OWN), false, OWN, Some(KEY)),
    ] {
        let references = [reference(own)];
        let scopes = [insert(100, 7, yields)];
        let keys = OperandKeys::new(&[], &references, &scopes);
        assert_eq!(keys.key(&references[0].id), Some(key));
        assert_eq!(keys.settled_member_key(&references[0].id), settled);
        assert_eq!(keys.key(&scopes[0].id), (!yields).then_some(KEY));
    }
}

#[test]
fn inserts_with_different_keys_give_their_one_reference_no_key() {
    let references = [reference(None)];
    let other = |key| crate::test_support::keyed_insert(STREAM, (200, 7), key, true);
    for (scopes, expected) in [
        ([insert(100, 7, true), other(KEY)], Some(KEY)),
        ([insert(100, 7, true), other(OWN)], None),
    ] {
        let keys = OperandKeys::new(&[], &references, &scopes);
        assert_eq!(keys.key(&references[0].id), expected);
    }
}

#[test]
fn an_insert_that_agrees_with_several_references_gives_no_key() {
    let mut second = reference(None);
    second.id = "f3d:xref:reference#1".into();
    let references = [reference(None), second];
    let scopes = [insert(100, 7, true)];
    let keys = OperandKeys::new(&[], &references, &scopes);
    for record in [&references[0].id, &references[1].id, &scopes[0].id] {
        assert_eq!(keys.key(record), None);
    }
    let scopes = [insert(100, 8, true)];
    let keys = OperandKeys::new(&[], &references, &scopes);
    assert_eq!(keys.key(&scopes[0].id), Some(KEY));
}

#[test]
fn settled_keys_hold_no_key_that_yields() {
    let scopes = [insert(100, 8, true), insert(200, 9, false)];
    let keys = OperandKeys::new(&[], &[], &scopes).settled().unwrap();
    assert_eq!(keys.key(&scopes[0].id), None);
    assert!(!keys.is_inserted(&scopes[0].id));
    assert_eq!(keys.key(&scopes[1].id), Some(KEY));
    assert!(keys.is_inserted(&scopes[1].id));
    assert!(keys.settled().is_none());
}
