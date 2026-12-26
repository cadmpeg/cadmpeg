// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn constrained_references_are_rewritten_and_enum_tokens_survive_name_collisions() {
    let original = "synthetic:private-member.f3d:record#1";
    let anonymous = "synthetic:repro0:record#1";
    let mut replacements = BTreeMap::from([(original.into(), anonymous.into())]);
    let fields = RecordFields {
        tokens: BTreeSet::from(["/kind".into(), "/parent".into()]),
        payloads: BTreeSet::new(),
    };
    let mut row =
        cadmpeg_core::json!({"id":original, "parent":original, "kind":"line", "name":"line"});
    sanitize_native(&mut row, "", "", false, &fields, &mut replacements);
    assert_eq!(row["id"], anonymous);
    assert_eq!(row["parent"], anonymous);
    assert_eq!(row["kind"], "line");
    assert_ne!(row["name"], "line");
    let mut next = cadmpeg_core::json!({"kind":"line"});
    sanitize_native(&mut next, "", "", false, &fields, &mut replacements);
    assert_eq!(next["kind"], "line");
    assert!(!row.to_string().contains("private-member.f3d"));
}

/// `payload` as the field `key` of a record after the privacy projection.
fn projected(key: &str, payload: &[u8]) -> String {
    let fields = RecordFields {
        tokens: BTreeSet::new(),
        payloads: BTreeSet::from([format!("/{key}")]),
    };
    let mut row = serde_json::Map::new();
    row.insert(key.into(), cadmpeg_core::text::lower_hex(payload).into());
    let mut row = Value::Object(row);
    sanitize_native(&mut row, "", "", false, &fields, &mut BTreeMap::new());
    row[key].as_str().unwrap().to_owned()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn a_byte_payload_that_holds_text_keeps_only_its_length() {
    let framed = |text: &[u8]| [&[7, 0, 0, 0][..], text, &[0, 0, 0xf0, 0x3f]].concat();
    for payload in [
        framed(b"Karl's part"),
        framed(b"PART"),
        framed("Деталь".as_bytes()),
        framed(&utf16("Karl")),
        framed(&utf16("Деталь")),
        framed(&utf16("歯車図面")),
        [&[1][..], &framed(&utf16("Karl"))].concat(),
    ] {
        assert_eq!(
            projected("raw_bytes", &payload),
            "00".repeat(payload.len()),
            "{payload:?}"
        );
    }
}

#[test]
fn a_byte_payload_of_numbers_and_guids_is_kept() {
    let guid = "0123ABCD-4567-89ab-cdef-0123456789ab";
    let numbers = [
        &1.0f64.to_le_bytes()[..],
        &(-2.5f64).to_le_bytes(),
        &257u32.to_le_bytes(),
        b"257",
    ]
    .concat();
    for payload in [
        numbers.clone(),
        [&numbers[..], guid.as_bytes(), &[0, 0]].concat(),
        [&numbers[..], &utf16(guid), &[0, 0]].concat(),
    ] {
        assert_eq!(
            projected("raw_bytes", &payload),
            cadmpeg_core::text::lower_hex(&payload)
        );
    }
    assert_eq!(projected("name_bytes", &[1, 2]), "0000");
}
