// SPDX-License-Identifier: Apache-2.0

use super::*;

const ITEM: u64 = 40;
const RESULTS: u64 = 41;
const COMPANION: u64 = 42;
const TIMESTAMPS: u64 = 43;
const OWNER: u64 = 44;

/// The slot of the tail after its results reference.
#[derive(Clone, Copy, Debug)]
enum Slot {
    Null,
    Names(u64),
    Omitted,
    /// Omitted together with the second evaluation epoch.
    OmittedWithEpoch,
}

fn local(bytes: &mut Vec<u8>, target: u64) {
    bytes.push(1);
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
}

/// The tail of f3d.md §3.1 from its state bytes on, after 30 bytes of the
/// record.
fn record(state: [u8; 3], one: bool, lanes: [u8; 2], own: Option<u64>) -> Vec<u8> {
    record_with(Slot::Null, state, one, lanes, own)
}

fn record_with(slot: Slot, state: [u8; 3], one: bool, lanes: [u8; 2], own: Option<u64>) -> Vec<u8> {
    let mut bytes = vec![0; 30];
    bytes.extend_from_slice(&state);
    local(&mut bytes, RESULTS);
    match slot {
        Slot::Null => bytes.push(0),
        Slot::Names(target) => local(&mut bytes, target),
        Slot::Omitted | Slot::OmittedWithEpoch => {}
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&260_u32.to_le_bytes());
    bytes.extend_from_slice(&0.5_f64.to_le_bytes());
    if !matches!(slot, Slot::OmittedWithEpoch) {
        bytes.extend_from_slice(&260_u32.to_le_bytes());
    }
    local(&mut bytes, COMPANION);
    if one {
        bytes.push(1);
    }
    bytes.extend_from_slice(&lanes);
    local(&mut bytes, TIMESTAMPS);
    match own {
        Some(target) => local(&mut bytes, target),
        None => bytes.push(0),
    }
    bytes.push(0);
    bytes
}

fn read(bytes: &[u8]) -> Option<DesignScopeTailFlags> {
    read_with(bytes, &[])
}

/// Reads `bytes` in a stream that also stores the tracked-results tables
/// `tables`.
fn read_with(bytes: &[u8], tables: &[u64]) -> Option<DesignScopeTailFlags> {
    let mut types = HashMap::from([
        (RESULTS, vec![RESULTS_TYPE_GUID]),
        (COMPANION, vec![COMPANION_TYPE_GUID]),
        (TIMESTAMPS, vec![TIMESTAMPS_TYPE_GUID]),
        (OWNER, vec![OWNER_GUID]),
    ]);
    types.extend(tables.iter().map(|table| (*table, vec![RESULTS_TYPE_GUID])));
    ItemTails {
        bytes,
        types: &types,
        frames: HashMap::from([(ITEM, (0, bytes.len()))]),
    }
    .flags(ITEM)
    .map(|(flags, _)| flags)
}

#[test]
fn the_slot_after_the_results_is_null_names_an_owner_record_or_is_omitted() {
    for slot in [
        Slot::Null,
        Slot::Names(OWNER),
        Slot::Omitted,
        Slot::OmittedWithEpoch,
    ] {
        for one in [true, false] {
            for own in [None, Some(ITEM)] {
                let tail = read(&record_with(slot, [0, 1, 0], one, [1, 1], own))
                    .unwrap_or_else(|| panic!("{slot:?}, {one}, {own:?}"));
                assert!(tail.suppressed() && tail.no_result && tail.rolled_back);
                assert_eq!(tail.state_offset, 30);
            }
        }
    }
    let other = record_with(Slot::Names(COMPANION), [0; 3], true, [0, 0], Some(ITEM));
    assert_eq!(read(&other), None);
}

/// With state byte 2 set and the slot omitted, the bytes from state byte 2 on
/// are also a reference to record `256 * RESULTS + 1` and a null slot.
#[test]
fn a_tail_that_fits_two_slot_forms_states_nothing() {
    let shifted = 256 * RESULTS + 1;
    let omitted = record_with(Slot::Omitted, [0, 0, 1], true, [1, 0], None);
    let tail = read(&omitted).expect("only the omitted slot fits");
    assert!(tail.unevaluated && tail.no_result && !tail.suppressed());
    assert_eq!(tail.state_offset, 30);
    assert_eq!(read_with(&omitted, &[shifted]), None);
}

/// [`context_record`] with the kind `kind` and the history-state identities
/// `states` before the kind and in the tail.
fn item_record(states: [u32; 2], kind: &str, label: &str, linked: &[u64]) -> Vec<u8> {
    let mut bytes = vec![0; 19];
    bytes.extend_from_slice(&states[0].to_le_bytes());
    for (text, ordinal) in [(kind, true), (label, false)] {
        let units = text.encode_utf16().collect::<Vec<_>>();
        bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        if ordinal {
            bytes.extend_from_slice(&3_u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 4]);
        }
    }
    bytes.extend_from_slice(&u32::try_from(linked.len()).unwrap().to_le_bytes());
    for target in linked {
        local(&mut bytes, *target);
    }
    let mut tail = record([0; 3], true, [0, 0], Some(ITEM)).split_off(30);
    // The state bytes, the results reference, and the null slot.
    let preceding = 3 + LOCAL_REFERENCE_LEN + 1;
    tail[preceding..preceding + 4].copy_from_slice(&states[1].to_le_bytes());
    bytes.extend(tail);
    bytes
}

/// Whether the item `bytes` of type `type_guid` is an unlinked derive context.
fn unlinked_derive(bytes: &[u8], type_guid: &'static str) -> bool {
    let types = HashMap::from([
        (ITEM, vec![type_guid]),
        (RESULTS, vec![RESULTS_TYPE_GUID]),
        (COMPANION, vec![COMPANION_TYPE_GUID]),
        (TIMESTAMPS, vec![TIMESTAMPS_TYPE_GUID]),
    ]);
    let tails = ItemTails {
        bytes,
        types: &types,
        frames: HashMap::from([(ITEM, (0, bytes.len()))]),
    }
    .of(&crate::design::test_support::timeline_of(&[ITEM]));
    let [tail] = tails.as_slice() else {
        panic!("one tail: {tails:?}");
    };
    tail.unlinked_derive
}

#[test]
fn a_context_with_another_kind_or_a_history_state_is_not_unlinked() {
    let null = u32::MAX;
    for label in ["", "a derive"] {
        for (states, kind, unlinked) in [
            ([null, null], CONTEXT_KIND, true),
            ([null, null], "DerivedContexts", false),
            ([null, null], "Derive", false),
            ([7, null], CONTEXT_KIND, false),
            ([null, 6], CONTEXT_KIND, false),
            ([7, 6], CONTEXT_KIND, false),
        ] {
            let bytes = item_record(states, kind, label, &[]);
            assert_eq!(
                unlinked_derive(&bytes, CONTEXT_TYPE_GUID),
                unlinked,
                "{label:?} {states:?} {kind}"
            );
        }
    }
}
