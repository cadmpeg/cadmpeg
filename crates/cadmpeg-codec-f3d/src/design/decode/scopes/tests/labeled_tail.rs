// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::lp_utf16;
use crate::test_support::push_reference_u64;
use cadmpeg_core::serde_erase::json;
const LABEL: &str = "Renamed";
/// The reference slot after the first tail reference.
#[derive(Clone, Copy)]
enum Slot {
    Null,
    Reference(u32),
}
struct PlainTail<'a> {
    kind: &'static str,
    label: &'a str,
    slot: Slot,
    second_epoch: bool,
    long_form: bool,
    references: [u32; 3],
    epochs: (u32, u32),
    state: [u8; 3],
    flags: (u8, u8),
    previous: u32,
}
impl Default for PlainTail<'_> {
    fn default() -> Self {
        Self {
            kind: "Draft",
            label: LABEL,
            slot: Slot::Null,
            second_epoch: true,
            long_form: true,
            references: [334, 333, 332],
            epochs: (252, 252),
            state: [0; 3],
            flags: (0, 0),
            previous: 9,
        }
    }
}
/// A scope with current state 7 and a plain tail, labeled unless the
/// label is empty; returns the frame and the end of the feature-family name.
fn plain_labeled_frame(tail: &PlainTail<'_>) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"378");
    bytes.extend_from_slice(&12u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    // Read as LP-UTF16 from the count, the reference's first code unit is a
    // control character, so the reference table reads as no family name.
    push_reference_u64(&mut bytes, 0x100);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    lp_utf16(&mut bytes, tail.kind);
    let kind_end = bytes.len();
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    lp_utf16(&mut bytes, tail.label);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&tail.state);
    push_reference_u64(&mut bytes, u64::from(tail.references[0]));
    match tail.slot {
        Slot::Null => bytes.push(0),
        Slot::Reference(record) => push_reference_u64(&mut bytes, u64::from(record)),
    }
    bytes.extend_from_slice(&tail.previous.to_le_bytes());
    bytes.extend_from_slice(&tail.epochs.0.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    if tail.second_epoch {
        bytes.extend_from_slice(&tail.epochs.1.to_le_bytes());
    }
    push_reference_u64(&mut bytes, u64::from(tail.references[1]));
    if tail.long_form {
        bytes.push(1);
    }
    bytes.extend_from_slice(&[tail.flags.0, tail.flags.1]);
    push_reference_u64(&mut bytes, u64::from(tail.references[2]));
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"261");
    bytes.extend_from_slice(&12u32.to_le_bytes());
    (bytes, kind_end)
}
fn parse_plain(bytes: &[u8]) -> Option<crate::records::feature::scope::DesignParameterScope> {
    crate::design::test_support::parse_scope_record(bytes, 12, "378", 0)
}

/// The type of the scope gives its family in place of the stored name.
#[test]
fn a_renamed_feature_with_a_direction_reads_its_tail_with_a_slot_reference() {
    for (kind, guid) in [
        ("SplitFace", "7C5886AE-A774-4848-A89C-C3A578A9763A"),
        ("SilhouetteSplit", "D1C361B7-FA73-4D59-9406-066780667135"),
    ] {
        let tail = PlainTail {
            kind,
            slot: Slot::Reference(56),
            ..PlainTail::default()
        };
        let (bytes, _) = plain_labeled_frame(&tail);
        let scope = parse_parameter_scope_with_type_guid(
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            12,
            &"378".to_owned().try_into().unwrap(),
            0,
            Some(guid),
        )
        .unwrap()
        .expect(kind);
        assert_eq!(scope.kind().as_str(), kind);
        assert_eq!(scope.label.as_ref().unwrap().value, LABEL);
        assert_eq!(scope.history_state_id(), Some(7));
        assert_eq!(scope.previous_history_state_id(), Some(9));
    }
}

/// Stored state bytes reload only where one is above `1` and they agree with
/// the set state bytes.
#[test]
fn scope_wire_refuses_stored_state_bytes_that_disagree_with_the_set_bytes() {
    let (bytes, _) = plain_labeled_frame(&PlainTail {
        state: [0, 0, 2],
        flags: (1, 0),
        ..PlainTail::default()
    });
    let scope = parse_plain(&bytes).expect("plain scope");
    let wire = json::to_value(&scope).unwrap();
    for stored in ["000001", "000200", "020002"] {
        let mut changed = wire.clone();
        changed["tail_flags"]["wide_state"] = cadmpeg_core::json!(stored);
        assert!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(changed)
                .is_err(),
            "stored {stored:?}"
        );
    }
}
#[test]
fn scope_wire_refuses_tail_flags_outside_the_tail_or_set_without_the_no_result_flag() {
    let (bytes, _) = plain_labeled_frame(&PlainTail {
        flags: (1, 1),
        ..PlainTail::default()
    });
    let scope = parse_plain(&bytes).expect("flagged scope");
    let wire = json::to_value(&scope).unwrap();
    for offset in [
        scope.feature_ordinal_offset() - 1,
        scope.paired_byte_offset() - 1,
        u64::MAX - 1,
        u64::MAX,
    ] {
        let mut moved = wire.clone();
        moved["tail_flags"]["no_result_offset"] = offset.into();
        assert!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(moved)
                .is_err(),
            "offset {offset}"
        );
    }
    let flags = scope.tail_flags.expect("flags");
    for offset in [
        scope.feature_ordinal_offset() - 1,
        flags.no_result_offset - 2,
    ] {
        let mut moved = wire.clone();
        moved["tail_flags"]["state_offset"] = offset.into();
        assert!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(moved)
                .is_err(),
            "state offset {offset}"
        );
    }
    let mut current = wire;
    current["tail_flags"]["no_result"] = false.into();
    current["tail_flags"]["suppression"] = cadmpeg_core::json!([false, true]);
    assert!(
        json::from_value::<crate::records::feature::scope::DesignParameterScope>(current).is_err()
    );
}
