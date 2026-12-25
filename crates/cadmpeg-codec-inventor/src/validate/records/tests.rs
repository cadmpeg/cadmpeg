// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

use super::{check_records, StoredTypes};
use crate::native::RseRecordRecord;
use crate::pmdc::PmDcReference;
use crate::record_identity::{Located, RecordPayload, RecordTypeId};

const TYPE: [u8; 16] = [0x11; 16];

struct Payload(PmDcReference);

impl RecordPayload for Payload {
    const KIND: &'static str = "test-record";
}

fn stored(ordinal: u32) -> RseRecordRecord {
    json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:rse:record#segment-{ordinal}"),
        "token": "segment", "ordinal": ordinal, "selector": 0, "type_index": 0,
        "type_id": crate::pmdc::type_id_string(TYPE),
        "payload_offset": 0, "payload_len": 0, "payload_sha256": "",
        "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": ""
    }))
    .expect("stored record")
}

fn typed(type_id: [u8; 16], segment: &str, ordinal: u32, reference: u32) -> Located<Payload> {
    Located::new(
        Payload(PmDcReference::from_packed(reference)),
        RecordTypeId::from_bytes(type_id),
        cadmpeg_ir::ids::IdentityKey::try_new(segment).expect("segment token"),
        ordinal,
    )
}

fn messages(records: &[Located<Payload>], rule: bool) -> Vec<String> {
    let raw = [stored(0), stored(1)];
    let mut findings = Vec::new();
    check_records(
        &mut findings,
        &StoredTypes::new(&raw),
        "test-record",
        records,
        |record, references| references.push(record.0),
        |_| rule,
    );
    findings
        .into_iter()
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn a_typed_record_names_its_stored_record_once_and_only_stored_records() {
    let unresolved = "Inventor PmDc test-record record or reference does not resolve";
    let repeated = "Inventor native data repeats a Inventor PmDc test record";
    // A null reference, a reference to the last record and a qualified one.
    for reference in [0, 2, 0x8000_0002] {
        assert!(messages(&[typed(TYPE, "segment", 0, reference)], true).is_empty());
    }
    for record in [
        typed(TYPE, "segment", 0, 3),
        typed(TYPE, "segment", 2, 0),
        typed(TYPE, "other", 0, 0),
        typed([0x22; 16], "segment", 0, 0),
    ] {
        assert_eq!(messages(&[record], true), [unresolved]);
    }
    assert_eq!(
        messages(
            &[typed(TYPE, "segment", 1, 0), typed(TYPE, "segment", 1, 0)],
            true
        ),
        [repeated]
    );
    assert_eq!(
        messages(&[typed(TYPE, "segment", 0, 0)], false),
        [unresolved]
    );
}
