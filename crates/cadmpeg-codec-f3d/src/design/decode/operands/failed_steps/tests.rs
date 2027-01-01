// SPDX-License-Identifier: Apache-2.0

use super::FailedSteps;
use crate::test_support::lost_reference_records::status_payload;
use crate::test_support::streams_fixture::design_metastream;
use crate::test_support::zip_fixture::{design_stream_archive, with_scan};
use crate::test_support::{indexed_header, optional_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::ids::{native_scope, qualify};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};

const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const TYPE: &str = "11111111-2222-3333-4444-555555555555";
const SCOPE: u32 = 8100;
const STATUS: u32 = 8102;
const MESSAGE: u32 = 8110;

/// How the tail of a scope stores the reference before its flags.
#[derive(Clone, Copy)]
enum Tail {
    Plain,
    Marked,
    Typed,
}

fn read(tail: Tail, word: u32) -> (FailedSteps, String) {
    let mut bulk = Vec::new();
    indexed_header(&mut bulk, *b"301", SCOPE);
    bulk.extend_from_slice(&[0; 20]);
    let type_guid = matches!(tail, Tail::Typed).then_some(TYPE);
    optional_reference(&mut bulk, u64::from(STATUS), type_guid);
    if matches!(tail, Tail::Marked) {
        bulk.push(1);
    }
    let flags = bulk.len();
    bulk.extend_from_slice(&[0; 2]);
    indexed_header(&mut bulk, *b"302", STATUS);
    let mut status = status_payload(&[MESSAGE], type_guid);
    let at = status.len() - 4;
    status[at..].copy_from_slice(&word.to_le_bytes());
    bulk.extend_from_slice(&status);
    indexed_header(&mut bulk, *b"303", MESSAGE);

    let id = format!("{}:design-parameter-scope#0", native_scope(ENTRY));
    let mut scope =
        DesignParameterScope::try_empty(&id, DesignFeatureKind::Chamfer, SCOPE).unwrap();
    scope.tail_flags = Some(DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: false,
        rolled_back: false,
        no_result_offset: u64_from_index(flags),
        envelope_offset: None,
    });
    let archive = design_stream_archive(ENTRY, &bulk, &design_metastream(&[]));
    let failed = with_scan(&archive, |scan| FailedSteps::read(scan, &[scope]).unwrap());
    (failed, id)
}

#[test]
fn the_status_word_of_a_scope_tells_whether_its_feature_failed() {
    for tail in [Tail::Plain, Tail::Marked, Tail::Typed] {
        for (word, expected) in [(0, false), (2, false), (3, true)] {
            let (failed, id) = read(tail, word);
            assert_eq!(failed.contains(&id), expected);
            assert_eq!(failed.is_empty(), !expected);
        }
    }
}

#[test]
fn the_scopes_of_a_member_document_keep_their_member() {
    let (failed, id) = read(Tail::Plain, 3);
    let map = |id: &str| qualify(id, "part").unwrap();
    let mut merged = FailedSteps::default();
    merged.merge_mapped(&failed, map);
    assert!(merged.contains(&map(&id)));
    assert!(!merged.contains(&id));
}
