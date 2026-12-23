// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::*;
use crate::records::feature::scope::DesignFeatureKind;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_instance_properties_and_design_with_metastream, with_scan,
};
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference, with_decode_context};

const LINK: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const IDENTITIES: u32 = 50;
const LINKED: u32 = 51;
const OWNER: u32 = 52;
const SECOND_OWNER: u32 = 53;
const CONTEXT: u32 = 54;
const COMPANION: u32 = 55;
const SKETCH: u32 = 56;
const SECOND_IDENTITIES: u32 = 57;
const SECOND_LINKED: u32 = 58;

fn count(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn id(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// A version 1 table that gives scope 10 the identities 100 and 101 as a
/// run, and each of `rows` as an `(identity, scope)` row.
fn identities(rows: &[(u64, u64)]) -> Vec<u8> {
    let mut out = vec![0; ZERO_RUN];
    count(&mut out, 1);
    id(&mut out, 10);
    count(&mut out, 2);
    id(&mut out, 100);
    id(&mut out, 101);
    count(&mut out, u32::try_from(rows.len()).unwrap());
    for (identity, scope) in rows {
        id(&mut out, *identity);
        id(&mut out, *scope);
    }
    count(&mut out, 1);
    id(&mut out, 10);
    push_marked_reference(&mut out, CONTEXT);
    out
}

/// A table that names scope 10 with the link `named` and links the scopes
/// 10 and 11 to [`LINK`].
fn linked(named: &str) -> Vec<u8> {
    let mut out = vec![0; ZERO_RUN];
    count(&mut out, 1);
    lp_utf16(&mut out, named);
    push_marked_reference(&mut out, 10);
    count(&mut out, 1);
    lp_utf16(&mut out, LINK);
    count(&mut out, 2);
    push_marked_reference(&mut out, 10);
    push_marked_reference(&mut out, 11);
    push_marked_reference(&mut out, CONTEXT);
    out
}

/// A table of either type without entries, whose `counts` runs are empty.
fn empty(counts: usize) -> Vec<u8> {
    let mut out = vec![0; ZERO_RUN + 4 * counts];
    push_marked_reference(&mut out, CONTEXT);
    out
}

/// A version 2 result owner of `scope` that lists the sketch, with the byte
/// of the scope-member type when `member_byte`.
fn result_owner(scope: u32, member_byte: bool) -> Vec<u8> {
    let mut out = vec![0; ZERO_RUN + 8];
    push_marked_reference(&mut out, scope);
    for run in 0..RESULT_RUNS {
        let listed = u32::from(run == SKETCH_RUN);
        count(&mut out, listed);
        if listed == 1 {
            push_marked_reference(&mut out, SKETCH);
        }
    }
    if member_byte {
        out.push(SCOPE_MEMBER_BYTE);
    }
    out.extend_from_slice(&[1, 0]);
    push_marked_reference(&mut out, COMPANION);
    out.push(0);
    push_marked_reference(&mut out, scope);
    out
}

struct Tables {
    identities: Vec<u8>,
    second_identities: Vec<u8>,
    linked: Vec<u8>,
    second_linked: Vec<u8>,
    owners: [Vec<u8>; 2],
    member_version: u32,
}

impl Default for Tables {
    fn default() -> Self {
        Self {
            identities: identities(&[(102, 11)]),
            second_identities: empty(3),
            linked: linked(LINK),
            second_linked: empty(2),
            owners: [result_owner(12, true), vec![0; 4]],
            member_version: 2,
        }
    }
}

/// The identities, the linked scopes and the listed sketches that `tables`
/// give the scopes 10, 11 and 12.
type Attached = (PersistentIdentities, Vec<Vec<u32>>, Vec<Vec<u32>>);

fn attached(tables: Tables) -> Attached {
    let types: Vec<(&str, &str, u32, &str, &[u64])> = vec![
        (PERSISTENT_ID_TABLE_TYPE, "", 1, "Fusion", &[50, 57]),
        (LINKED_SCOPE_TABLE_TYPE, "", 0, "Fusion", &[51, 58]),
        (RESULT_OWNER_TYPE, SCOPE_MEMBER_TYPE, 2, "Fusion", &[52, 53]),
        (TIMELINE_CONTEXT_TYPE, "", 1, "Fusion", &[54]),
        (RESULT_COMPANION_TYPE, "", 1, "Fusion", &[55]),
        (SKETCH_CONTAINER_TYPE_GUID, "", 1, "MSketch", &[56]),
        (SCOPE_MEMBER_TYPE, "", tables.member_version, "Fusion", &[]),
    ];
    let [first, second] = tables.owners;
    let mut bulk = Vec::new();
    let mut records = Vec::new();
    for (tag, entity, payload) in [
        (b"256", IDENTITIES, tables.identities),
        (b"257", LINKED, tables.linked),
        (b"258", OWNER, first),
        (b"258", SECOND_OWNER, second),
        (b"259", CONTEXT, Vec::new()),
        (b"260", COMPANION, Vec::new()),
        (b"261", SKETCH, Vec::new()),
        (b"256", SECOND_IDENTITIES, tables.second_identities),
        (b"257", SECOND_LINKED, tables.second_linked),
    ] {
        records.push((u64::from(entity), u64::try_from(bulk.len()).unwrap()));
        indexed_header(&mut bulk, *tag, entity);
        bulk.extend_from_slice(&payload);
    }
    let archive = f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        &[],
        &[],
        &bulk,
        &design_metastream_with_records(&types, &records),
    );
    with_scan(&archive, |scan| {
        let stream = scan
            .entries
            .iter()
            .find(|entry| {
                entry.name.ends_with("BulkStream.dat")
                    && scan.is_design_stream(entry, ContainerRole::Bulkstream)
            })
            .map(|entry| crate::ids::native_scope(&entry.name))
            .expect("a Design stream");
        let mut scopes = [10, 11, 12].map(|record| {
            DesignParameterScope::empty(
                &format!("{stream}:design-parameter-scope#{record}"),
                DesignFeatureKind::Extrude,
                record,
            )
        });
        let mut identities = with_decode_context(|ctx| attach(ctx, scan, &mut scopes)).unwrap();
        (
            identities.remove(&stream).unwrap_or_default(),
            scopes
                .iter()
                .map(|scope| scope.linked_scopes.clone())
                .collect(),
            scopes
                .iter()
                .map(|scope| scope.result_sketches.clone())
                .collect(),
        )
    })
}

#[test]
fn the_tables_of_a_segment_join_identities_linked_scopes_and_sketches_to_its_scopes() {
    let (identities, linked, sketches) = attached(Tables::default());
    assert_eq!(
        identities,
        BTreeMap::from([(100, 10), (101, 10), (102, 11)])
    );
    assert_eq!(linked, [vec![10, 11], vec![], vec![]]);
    assert_eq!(sketches, [vec![], vec![], vec![SKETCH]]);
}

#[test]
fn a_table_that_does_not_have_its_grammar_states_nothing() {
    let none = PersistentIdentities::new();
    let two_scopes = Tables {
        identities: identities(&[(100, 11)]),
        ..Tables::default()
    };
    assert_eq!(attached(two_scopes).0, none);
    let mut longer = identities(&[]);
    longer.push(0);
    let longer = Tables {
        identities: longer,
        ..Tables::default()
    };
    assert_eq!(attached(longer).0, none);
    let unnamed = Tables {
        linked: linked("1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"),
        ..Tables::default()
    };
    assert!(attached(unnamed).1.iter().all(Vec::is_empty));
}

#[test]
fn the_tables_of_several_timeline_contexts_state_their_entries_together() {
    let mut more = vec![0; ZERO_RUN];
    count(&mut more, 0);
    count(&mut more, 1);
    id(&mut more, 200);
    id(&mut more, 12);
    count(&mut more, 0);
    push_marked_reference(&mut more, CONTEXT);
    let (identities_of, ..) = attached(Tables {
        second_identities: more,
        ..Tables::default()
    });
    assert_eq!(
        identities_of,
        BTreeMap::from([(100, 10), (101, 10), (102, 11), (200, 12)])
    );
    // The two tables give the identity 102 to different scopes.
    let (contradicted, ..) = attached(Tables {
        identities: identities(&[(102, 11)]),
        second_identities: identities(&[(102, 12)]),
        ..Tables::default()
    });
    assert!(contradicted.is_empty());
    let (_, unread, _) = attached(Tables {
        second_linked: vec![0; 4],
        ..Tables::default()
    });
    assert!(unread.iter().all(Vec::is_empty));
}

#[test]
fn a_result_owner_stores_the_member_byte_that_its_type_table_states() {
    let sketches = |member_version, member_byte| {
        attached(Tables {
            owners: [result_owner(12, member_byte), vec![0; 4]],
            member_version,
            ..Tables::default()
        })
        .2
        .remove(2)
    };
    assert_eq!(sketches(2, true), [SKETCH]);
    assert_eq!(sketches(1, false), [SKETCH]);
    assert!(sketches(2, false).is_empty());
    assert!(sketches(1, true).is_empty());
    assert!(sketches(3, true).is_empty());
}

#[test]
fn a_sketch_that_two_result_owners_list_is_a_result_of_neither() {
    let (_, _, sketches) = attached(Tables {
        owners: [result_owner(12, true), result_owner(11, true)],
        ..Tables::default()
    });
    assert!(sketches.iter().all(Vec::is_empty));
}
