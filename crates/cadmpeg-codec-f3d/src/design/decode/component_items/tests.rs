// SPDX-License-Identifier: Apache-2.0

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;

use super::{
    component_record, created, mark, Created, DesignComponentItem, Record, COLLECTION_REFERENCE,
};
use crate::records::feature::derived_base::DesignDerivedBaseRun;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const ITEM: u32 = 212;
const COLLECTION: u32 = 242;

fn header(bytes: &mut Vec<u8>, tag: [u8; 3], record: u32) {
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&tag);
    bytes.extend_from_slice(&record.to_le_bytes());
}

fn reference(bytes: &mut Vec<u8>, record: u32, guid: Option<&str>) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(record).to_le_bytes());
    if let Some(guid) = guid {
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        bytes.extend_from_slice(guid.as_bytes());
    }
    bytes.extend_from_slice(&[0; 2]);
}

/// A component record, with `flags` after its aggregate reference, and where
/// its paired header starts.
fn record(flags: &[u8], typed: bool) -> (Vec<u8>, usize) {
    let guid = |guid: &'static str| typed.then_some(guid);
    let mut bytes = Vec::new();
    header(&mut bytes, *b"300", 248);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    reference(
        &mut bytes,
        219,
        guid("E03784ED-5E19-4E14-B9F2-3B07017018CD"),
    );
    bytes.extend_from_slice(flags);
    reference(
        &mut bytes,
        249,
        guid("6CCF41D5-40BE-48ED-A834-18F3EAED6C57"),
    );
    reference(
        &mut bytes,
        ITEM,
        guid("B0EEF272-DF39-419E-905C-38FDB5032817"),
    );
    bytes.push(0);
    let paired = bytes.len();
    header(&mut bytes, *b"258", 248);
    bytes.extend_from_slice(&[0; 8]);
    reference(
        &mut bytes,
        COLLECTION,
        guid("3A6D1E62-99F8-4E32-BAAA-DBA0A2CFB27C"),
    );
    (bytes, paired)
}

#[test]
fn a_component_record_names_its_item_and_its_owner_collection_in_each_form() {
    for (flags, typed, len, item) in [
        (&[0, 0][..], false, 88, 46),
        (&[1, 1][..], false, 88, 46),
        (&[1, 0, 0][..], false, 89, 47),
        (&[0, 0][..], true, 248, 126),
    ] {
        let (bytes, paired) = record(flags, typed);
        assert_eq!(bytes.len(), len);
        assert_eq!(
            component_record(&bytes, paired),
            Some((
                Located {
                    value: ITEM,
                    offset: item + 1
                },
                COLLECTION
            )),
            "{flags:?} {typed}"
        );
    }
}

#[test]
fn a_component_record_with_other_bytes_names_no_item() {
    let (bytes, paired) = record(&[0, 0], false);
    for at in [11, 20, 21, 22, 35, 46, 57, 69, 76, 77, 87] {
        let mut other = bytes.clone();
        other[at] ^= 2;
        assert_eq!(component_record(&other, paired), None, "byte {at}");
    }
    assert_eq!(component_record(&bytes[..87], paired), None);
    assert_eq!(component_record(&bytes, paired - 1), None);
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(component_record(&longer, paired), None);
}

/// What the records `(known, bytes, start)` name, where [`ITEM`] is the one
/// PCB item.
fn created_by(records: &[(bool, &[u8], usize)], paired: usize) -> Created {
    created(
        records.iter().map(|(known, bytes, start)| Record {
            known: *known,
            bytes,
            start: *start,
            paired,
        }),
        &HashSet::from([u64::from(ITEM)]),
    )
}

#[test]
fn a_collection_that_two_records_name_has_no_item() {
    let (bytes, paired) = record(&[0, 0], false);
    let one = created_by(&[(true, &bytes, 1000)], paired);
    let item = Located {
        value: ITEM,
        offset: 1047,
    };
    assert_eq!(one.items, HashMap::from([(COLLECTION, Some(item))]));
    assert!(!one.unread);
    let two = created_by(&[(true, &bytes, 1000), (true, &bytes, 2000)], paired);
    assert_eq!(two.items, HashMap::from([(COLLECTION, None)]));
}

#[test]
fn a_record_that_does_not_read_and_names_a_pcb_item_is_unread() {
    let (bytes, paired) = record(&[0, 0], false);
    let version = created_by(&[(false, &bytes, 0)], paired);
    assert!(version.unread && version.items.is_empty());
    let mut refused = bytes.clone();
    refused[69] ^= 2;
    assert!(created_by(&[(true, &refused, 0)], paired).unread);
    let mut other = refused;
    other[47] ^= 2;
    assert!(!created_by(&[(true, &other, 0)], paired).unread);
}

/// A scope of `kind` that stores `state` after the history state 2.
fn scope_of(kind: DesignFeatureKind, state: Option<i64>) -> DesignParameterScope {
    let mut scope =
        DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#0"), kind, 322);
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.history_state_id = Some(3);
            draft.previous_history_state_id = Some(2);
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
        .try_edit(|draft| draft.history_state_id = state)
        .unwrap();
    scope
}

/// The item of `scope`, and whether it is unread, where its paired record in
/// `stream` names [`COLLECTION`].
fn marks(
    scope: &DesignParameterScope,
    created: &Created,
    stream: &str,
) -> (Option<DesignComponentItem>, bool) {
    marks_beside(scope, created, stream, &HashSet::new())
}

/// [`marks`], where the scopes `placed` belong to other timeline items.
fn marks_beside(
    scope: &DesignParameterScope,
    created: &Created,
    stream: &str,
    placed: &HashSet<u64>,
) -> (Option<DesignComponentItem>, bool) {
    let mut bytes = vec![0; usize::try_from(scope.paired_byte_offset()).unwrap()];
    header(&mut bytes, *b"258", 322);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, COLLECTION, None);
    let mut scopes = [scope.clone()];
    let arena = DecodeArena::new();
    let (_, view) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
    mark(
        view,
        stream,
        created,
        (&HashSet::from([u64::from(ITEM)]), placed),
        &mut scopes,
    );
    (scopes[0].component_item, scopes[0].component_unread)
}

#[test]
fn a_scope_that_can_change_a_body_and_has_no_one_record_is_unread() {
    let several = Created {
        items: HashMap::from([(COLLECTION, None)]),
        unread: false,
    };
    let refused = Created {
        items: HashMap::new(),
        unread: true,
    };
    let derived = || DesignFeatureKind::native("Derived Base Feature");
    for created in [&several, &refused] {
        for (kind, state, unread) in [
            (DesignFeatureKind::Extrude, Some(3), true),
            (DesignFeatureKind::Extrude, None, true),
            (DesignFeatureKind::Extrude, Some(2), false),
            (DesignFeatureKind::Sketch, None, false),
            (derived(), Some(3), true),
        ] {
            let scope = scope_of(kind.clone(), state);
            assert_eq!(
                marks(&scope, created, STREAM),
                (None, unread),
                "{kind:?} {state:?}"
            );
        }
        let mut owned = scope_of(derived(), Some(3));
        let located = |value| Located { value, offset: 0 };
        owned.derived_base_run = Some(DesignDerivedBaseRun {
            owner: located(51),
            results: vec![located(41)],
        });
        assert_eq!(marks(&owned, created, STREAM), (None, true));
    }
}

#[test]
fn a_scope_of_another_timeline_item_takes_no_item_and_is_not_unread() {
    let scope = scope_of(DesignFeatureKind::Extrude, None);
    let item = Located {
        value: ITEM,
        offset: 47,
    };
    for (named, item, unread) in [(Some(item), true, false), (None, false, true)] {
        let created = Created {
            items: HashMap::from([(COLLECTION, named)]),
            unread: false,
        };
        let marked = |placed: &[u64]| {
            let placed = placed.iter().copied().collect();
            marks_beside(&scope, &created, STREAM, &placed)
        };
        let (found, open) = marked(&[321]);
        assert_eq!((found.is_some(), open), (item, unread));
        assert_eq!(marked(&[322]), (None, false));
    }
}

#[test]
fn a_scope_takes_the_item_of_its_owner_collection() {
    let mut scope = scope_of(DesignFeatureKind::native("Board"), Some(3));
    let paired = usize::try_from(scope.paired_byte_offset()).unwrap();
    let item = Located {
        value: ITEM,
        offset: 47,
    };
    let named = |item: Option<Located<u32>>| Created {
        items: HashMap::from([(COLLECTION, item)]),
        unread: false,
    };
    let marked = |scope: &DesignParameterScope, item: Option<Located<u32>>, stream: &str| {
        marks(scope, &named(item), stream).0
    };
    let found = marked(&scope, Some(item), STREAM).unwrap();
    assert_eq!(
        found,
        DesignComponentItem {
            item,
            collection: Located {
                value: COLLECTION,
                offset: u64::try_from(paired + COLLECTION_REFERENCE + 1).unwrap(),
            },
        }
    );
    assert_eq!(marked(&scope, None, STREAM), None);
    assert_eq!(marked(&scope, Some(item), "f3d:other"), None);

    assert!(!marks(&scope, &named(Some(item)), STREAM).1);
    let group = Located { value: 213, ..item };
    assert_eq!(marks(&scope, &named(Some(group)), STREAM), (None, false));
    assert_eq!(marks(&scope, &named(None), STREAM), (None, true));
    let none = |unread| Created {
        items: HashMap::new(),
        unread,
    };
    assert_eq!(marks(&scope, &none(true), STREAM), (None, true));
    assert_eq!(marks(&scope, &none(false), STREAM), (None, false));

    scope.component_item = Some(found);
    let wire = json::to_value(&scope).unwrap();
    let decoded: DesignParameterScope = json::from_value(wire).unwrap();
    assert_eq!(decoded.component_item, Some(found));
    scope.component_item = Some(DesignComponentItem {
        collection: Located {
            offset: found.collection.offset + 1,
            ..found.collection
        },
        ..found
    });
    let wire = json::to_value(&scope).unwrap();
    assert!(json::from_value::<DesignParameterScope>(wire).is_err());
}
