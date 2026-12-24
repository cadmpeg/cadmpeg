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
const EXTERNAL_DERIVE: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";
const PASTE: &str = "BA3059E4-4B23-4D02-9D18-E7BB95C991F3";
const PCB: &str = "B0EEF272-DF39-419E-905C-38FDB5032817";
const BASE_FEATURE: &str = "428956BD-9A5B-462C-82AF-52C5305D22F7";
const RESULTS: &str = "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA";
const COMPANION: &str = "5FBE538E-139B-46D4-BCAF-CC796D1E1F78";
const TIMESTAMPS: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const RECORD: u32 = 700;
/// A scope record that the decoder does not read.
const UNREAD: u32 = 650;

/// The members of an item that stores no history state and associates the
/// records `associated`, for the versions 3 or 4, 3 and 2 of its base types.
fn item(kind: &str, associated: &[u32]) -> Vec<u8> {
    stateful_item(kind, u32::MAX, associated)
}

/// [`item`] with the current history state `state`.
fn stateful_item(kind: &str, state: u32, associated: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0; 19];
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 7]);
    bytes.extend_from_slice(&state.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&u32::try_from(associated.len()).unwrap().to_le_bytes());
    for record in associated {
        push_reference_u64(&mut bytes, u64::from(*record));
    }
    bytes.extend_from_slice(&[0; 3]);
    push_reference_u64(&mut bytes, 40);
    bytes.push(0);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    push_reference_u64(&mut bytes, 41);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut bytes, 42);
    if associated.is_empty() {
        bytes.push(0);
    } else {
        push_reference_u64(&mut bytes, u64::from(RECORD));
    }
    bytes.push(0);
    bytes
}

/// The messages of `history.state-unread` and `history.state-held` in the
/// decode of a design whose one timeline item has the type `class` and the
/// members `record`.
fn state_losses(class: &'static str, record: &[u8]) -> [Vec<String>; 2] {
    let codes = [
        F3dLossCode::HistoryStateUnread,
        F3dLossCode::HistoryStateHeld,
    ];
    losses_of(4, (class, record), codes)
}

/// The messages of each of `codes` in the decode of that design, where the
/// operation base type has the version `version`.
fn losses_of<const N: usize>(
    version: u32,
    (class, record): (&'static str, &[u8]),
    codes: [F3dLossCode; N],
) -> [Vec<String>; N] {
    let mut archive = RecordArchive::new();
    archive.append((BASE_FEATURE, 1), UNREAD, &[0; 4], &[]);
    archive.append((RESULTS, 2), 40, &[0; 4], &[]);
    archive.append((COMPANION, 1), 41, &[0; 4], &[]);
    archive.append((TIMESTAMPS, 1), 42, &[0; 4], &[]);
    archive.append((class, 3), RECORD, record, &[]);
    for (guid, version) in [(SCOPE, version), (EVALUATION, 3), (ITEM, 2)] {
        archive.class(guid, version, &[]);
    }
    for (guid, base) in [
        (BASE_FEATURE, SCOPE),
        (class, SCOPE),
        (SCOPE, EVALUATION),
        (EVALUATION, ITEM),
    ] {
        archive.derive(guid, base);
    }
    let decoded = super::decode(archive.finish(&synthetic_geometry_smbh(), RECORD));
    codes.map(|code| {
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .map(|loss| loss.message.clone())
            .collect()
    })
}

fn assert_unread(losses: &[Vec<String>; 2]) {
    let [unread, held] = losses;
    assert_eq!((unread.len(), held.len()), (1, 0), "{losses:?}");
    assert!(
        unread[0].contains("its scope tail is not read"),
        "{losses:?}"
    );
}

#[test]
fn a_removal_or_an_external_derive_with_a_null_state_holds_every_history() {
    for (class, kind, associated) in [
        (REMOVE_INSTANCE, "RemoveInstance", &[][..]),
        (EXTERNAL_DERIVE, "ExternalDerived", &[RECORD][..]),
    ] {
        let record = item(kind, associated);
        let [unread, held] = state_losses(class, &record);
        assert_eq!((unread.len(), held.len()), (0, 1), "{kind}: {unread:?}");
        let [inferred] = losses_of(4, (class, &record), [F3dLossCode::HistoryStateInferred]);
        let derives = inferred
            .iter()
            .filter(|message| message.contains("is assumed to change no history"));
        assert_eq!(
            derives.count(),
            usize::from(kind == "ExternalDerived"),
            "{inferred:?}"
        );
        let mut longer = record;
        longer.push(0);
        assert_unread(&state_losses(class, &longer));
    }
}

#[test]
fn an_assembly_item_whose_state_no_history_stores_holds_every_history() {
    let record = stateful_item("Paste", 900, &[]);
    let [unread, held] = state_losses(PASTE, &record);
    assert_eq!((unread.len(), held.len()), (0, 1), "{unread:?}");
    let [inferred] = losses_of(4, (PASTE, &record), [F3dLossCode::HistoryStateInferred]);
    let [message] = &inferred[..] else {
        panic!("one loss: {inferred:?}")
    };
    assert!(message.contains("gives the history state 900"), "{message}");
}

#[test]
fn a_block_of_an_earlier_version_names_the_assumed_layout() {
    let record = item("RemoveInstance", &[]);
    for (version, assumed) in [(4, false), (3, true)] {
        let [held, inferred] = losses_of(
            version,
            (REMOVE_INSTANCE, &record),
            [
                F3dLossCode::HistoryStateHeld,
                F3dLossCode::HistoryStateInferred,
            ],
        );
        assert_eq!(held.len(), 1, "{version}");
        let named = inferred
            .iter()
            .filter(|message| message.contains("of version 3 of the base type"));
        assert_eq!(named.count(), usize::from(assumed), "{inferred:?}");
    }
}

#[test]
fn a_derive_that_owns_an_unread_scope_keeps_its_state_unread() {
    let record = item("ExternalDerived", &[RECORD, UNREAD]);
    assert_unread(&state_losses(EXTERNAL_DERIVE, &record));
}

#[test]
fn another_item_with_a_null_state_stays_an_item_without_a_scope_tail() {
    assert_unread(&state_losses(PCB, &item("PCB", &[RECORD])));
}
