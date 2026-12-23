// SPDX-License-Identifier: Apache-2.0
//! The history states of timeline items of a synthetic design that hold no
//! parameter scope.

use crate::loss::F3dLossCode;
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::{lp_utf16, push_reference_u64};

const SCOPE: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
const EVALUATION: &str = "E8BDB9D4-2E39-405C-B05E-E2206AD3F125";
const ITEM: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";
const REMOVE_INSTANCE: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
const RECORD: u32 = 700;

/// The members of a removal of an occurrence, whose scope block stores no
/// history state, for the versions 4, 3 and 2 of its base types.
fn removal() -> Vec<u8> {
    let mut bytes = vec![0; 19];
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 7]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "RemoveInstance");
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    push_reference_u64(&mut bytes, 40);
    bytes.push(0);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    push_reference_u64(&mut bytes, 41);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut bytes, 42);
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn unread_states(record: &[u8]) -> Vec<String> {
    let mut archive = RecordArchive::new();
    archive.append((REMOVE_INSTANCE, 3), RECORD, record, &[]);
    for (guid, version) in [(SCOPE, 4), (EVALUATION, 3), (ITEM, 2)] {
        archive.class(guid, version, &[]);
    }
    for (guid, base) in [
        (REMOVE_INSTANCE, SCOPE),
        (SCOPE, EVALUATION),
        (EVALUATION, ITEM),
    ] {
        archive.derive(guid, base);
    }
    super::decode(archive.finish(&synthetic_geometry_smbh(), RECORD))
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateUnread.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_removal_of_an_occurrence_with_a_null_state_leaves_no_state_unread() {
    let record = removal();
    assert_eq!(unread_states(&record), Vec::<String>::new());
    let mut longer = record;
    longer.push(0);
    let unread = unread_states(&longer);
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(
        unread[0].contains("its scope tail is not read"),
        "{unread:?}"
    );
}
