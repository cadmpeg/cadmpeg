// SPDX-License-Identifier: Apache-2.0
use crate::test_support::test_wire::assert_canonical_wire;

#[test]
fn unicode_record_wire_derives_exact_utf16_and_rejects_disagreement() {
    let wire = r#"{"id":"unicode","stream_ordinal":0,"xmt":2,"code_units":[78,88,55357,56960],"value":"NX🚀","byte_len":8,"inflated_offset":0}"#;
    let _ = assert_canonical_wire::<crate::native::parasolid::ParasolidEntity62UnicodeRecord>(wire);
    let inconsistent = wire.replace("[78,88,55357,56960]", "[78,88,55357]");
    assert!(
        serde_json::from_str::<crate::native::parasolid::ParasolidEntity62UnicodeRecord>(
            &inconsistent
        )
        .is_err()
    );
}
