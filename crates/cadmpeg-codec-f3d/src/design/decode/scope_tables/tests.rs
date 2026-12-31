// SPDX-License-Identifier: Apache-2.0

use crate::design::registrations::RESULT_OWNER_TYPE;
use std::collections::BTreeMap;

use super::*;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_instance_properties_and_design_with_metastream, with_scan,
};
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference, with_decode_context};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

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

fn empty(counts: usize) -> Vec<u8> {
    let mut out = vec![0; ZERO_RUN + 4 * counts];
    push_marked_reference(&mut out, CONTEXT);
    out
}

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

fn result_owner_without_sketches(scope: u32) -> Vec<u8> {
    let mut out = vec![0; ZERO_RUN + 8];
    push_marked_reference(&mut out, scope);
    for _ in 0..RESULT_RUNS {
        count(&mut out, 0);
    }
    out.push(SCOPE_MEMBER_BYTE);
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
    /// An entity that the linked-scope table type names and no record holds.
    absent_record: Option<u64>,
}

impl Default for Tables {
    fn default() -> Self {
        Self {
            identities: identities(&[(102, 11)]),
            second_identities: empty(3),
            linked: linked(LINK),
            second_linked: empty(2),
            owners: [result_owner(12, true), result_owner_without_sketches(11)],
            member_version: 2,
            absent_record: None,
        }
    }
}

type Attached = (
    PersistentIdentities,
    Vec<Vec<u32>>,
    Vec<Vec<u32>>,
    Vec<LossNote>,
);

fn archive(tables: Tables) -> Vec<u8> {
    let linked_entities: Vec<u64> = [51, 58].into_iter().chain(tables.absent_record).collect();
    let types: Vec<(&str, &str, u32, &str, &[u64])> = vec![
        (PERSISTENT_ID_TABLE_TYPE, "", 1, "Fusion", &[50, 57]),
        (LINKED_SCOPE_TABLE_TYPE, "", 0, "Fusion", &linked_entities),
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
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        &[],
        &[],
        &bulk,
        &design_metastream_with_records(&types, &records),
    )
}

fn attached(tables: Tables) -> Attached {
    let archive = archive(tables);
    with_scan(&archive, |scan| {
        let stream = scan
            .entries
            .iter()
            .find(|entry| {
                entry.name.ends_with("BulkStream.dat")
                    && scan.is_design_stream(entry, ContainerRole::Bulkstream)
            })
            .map(|entry| cadmpeg_f3d_native::ids::native_scope(&entry.name))
            .expect("a Design stream");
        let mut scopes = [10, 11, 12].map(|record| {
            DesignParameterScope::try_empty(
                &format!("{stream}:design-parameter-scope#{record}"),
                DesignFeatureKind::Extrude,
                record,
            )
            .unwrap()
        });
        let mut losses = Vec::new();
        let mut identities =
            with_decode_context(|ctx| attach(ctx, scan, &mut scopes, &mut losses)).unwrap();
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
            losses,
        )
    })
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
    let (identities_of, _, _, losses) = attached(Tables {
        second_identities: more,
        ..Tables::default()
    });
    assert!(losses.is_empty());
    assert_eq!(
        identities_of,
        BTreeMap::from([(100, 10), (101, 10), (102, 11), (200, 12)])
    );
    let (contradicted, _, _, losses) = attached(Tables {
        identities: identities(&[(102, 11)]),
        second_identities: identities(&[(102, 12)]),
        ..Tables::default()
    });
    assert!(contradicted.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeTableUnread.kind());
    let (_, unread, _, losses) = attached(Tables {
        second_linked: vec![0; 4],
        ..Tables::default()
    });
    assert!(unread.iter().all(Vec::is_empty));
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeTableUnread.kind());
}

#[test]
fn a_sketch_that_two_result_owners_list_is_a_result_of_neither() {
    let (_, _, sketches, _) = attached(Tables {
        owners: [result_owner(12, true), result_owner(11, true)],
        ..Tables::default()
    });
    assert!(sketches.iter().all(Vec::is_empty));
}

fn only_an_unread_scope_table(losses: &[LossNote]) {
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].code, F3dLossCode::ScopeTableUnread.kind());
}

#[test]
fn a_result_owner_that_does_not_read_is_reported() {
    let (_, _, _, losses) = attached(Tables {
        owners: [result_owner(12, true), vec![0; 4]],
        ..Tables::default()
    });
    only_an_unread_scope_table(&losses);
}

#[test]
fn a_sketch_listed_by_two_result_owners_is_reported() {
    let (_, _, sketches, losses) = attached(Tables {
        owners: [result_owner(12, true), result_owner(11, true)],
        ..Tables::default()
    });
    assert!(sketches.iter().all(Vec::is_empty));
    only_an_unread_scope_table(&losses);
}

#[test]
fn a_table_record_that_no_record_index_holds_is_reported() {
    let (_, _, _, losses) = attached(Tables {
        owners: [result_owner(12, true), result_owner_without_sketches(11)],
        absent_record: Some(99),
        ..Tables::default()
    });
    only_an_unread_scope_table(&losses);
}

#[test]
fn a_design_decode_without_history_reports_an_unread_scope_table() {
    use cadmpeg_core::decode::{DecodeDemand, DecodeDepth, NativeDemand, Product};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let mut unread = linked(LINK);
    unread.push(0);
    let archive = archive(Tables {
        linked: unread,
        ..Tables::default()
    });
    let options = DecodeOptions {
        demand: DecodeDemand::at(DecodeDepth::Design)
            .with_native(NativeDemand::None)
            .without(Product::ModelingHistory)
            .without(Product::StoredStates),
        ..DecodeOptions::default()
    };
    let decoded = crate::F3dCodec
        .decode(&mut std::io::Cursor::new(archive), &options)
        .unwrap();
    let reports = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::ScopeTableUnread.kind())
        .count();
    assert_eq!(reports, 1);
}
