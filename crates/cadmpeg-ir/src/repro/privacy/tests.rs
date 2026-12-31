// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn constrained_references_are_rewritten_and_enum_tokens_survive_name_collisions() {
    let original = "synthetic:private-member.f3d:record#1";
    let anonymous = "synthetic:repro0:record#1";
    let mut replacements = BTreeMap::from([(original.into(), anonymous.into())]);
    let fields = RecordFields {
        tokens: BTreeSet::from(["/kind".into(), "/parent".into()]),
        ..RecordFields::new()
    };
    let mut row =
        cadmpeg_core::json!({"id":original, "parent":original, "kind":"line", "name":"line"});
    sanitize(
        &mut row,
        "",
        "",
        false,
        SanitizeTarget::Native(&fields),
        &mut replacements,
    );
    assert_eq!(row["id"], anonymous);
    assert_eq!(row["parent"], anonymous);
    assert_eq!(row["kind"], "line");
    assert_ne!(row["name"], "line");
    let mut next = cadmpeg_core::json!({"kind":"line"});
    sanitize(
        &mut next,
        "",
        "",
        false,
        SanitizeTarget::Native(&fields),
        &mut replacements,
    );
    assert_eq!(next["kind"], "line");
    assert!(!row.to_string().contains("private-member.f3d"));
}

/// `payload` as the field `key` of a record after the privacy projection.
fn projected(key: &str, payload: &[u8]) -> String {
    let fields = RecordFields {
        payloads: BTreeSet::from([format!("/{key}")]),
        ..RecordFields::new()
    };
    let mut row = serde_json::Map::new();
    row.insert(key.into(), cadmpeg_core::text::lower_hex(payload).into());
    let mut row = Value::Object(row);
    sanitize(
        &mut row,
        "",
        "",
        false,
        SanitizeTarget::Native(&fields),
        &mut BTreeMap::new(),
    );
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
        framed(b"\xc4\xe5\xf2\xe0\xeb\xfc"),
        framed(b"\x8e\x95\x8e\xd4\x90\x7d\x96\xca"),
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

/// The record that `T` reads from `json` after the privacy projection.
fn projected_record<T: serde::de::DeserializeOwned + serde::Serialize>(record: &T) -> Value {
    let id = "synthetic:s:record#1";
    let mut namespace = crate::native::NativeNamespace::default();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let ctx =
        cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 1 << 20).unwrap();
    let mut row = cadmpeg_core::serde_erase::json::to_value(record).unwrap();
    row["id"] = id.into();
    namespace.set_arena(&ctx, "rows", &[row.clone()]).unwrap();
    let fields = crate::native::privacy::collect(100, || {
        namespace
            .arena_as_for_decode::<T>(&ctx, "rows")
            .map_err(CodecError::from)?;
        Ok(())
    })
    .unwrap();
    let mut replacements = BTreeMap::from([(id.to_owned(), id.to_owned())]);
    let empty = RecordFields::default();
    sanitize(
        &mut row,
        "",
        "",
        false,
        SanitizeTarget::Native(fields.get(id).unwrap_or(&empty)),
        &mut replacements,
    );
    row
}

#[test]
fn a_payload_stored_as_numbers_that_holds_text_keeps_only_its_length() {
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Lanes {
        id: String,
        raw: Vec<u8>,
        code_page: Vec<u8>,
        units: Vec<u16>,
        rows: Vec<Vec<u8>>,
        name_units: [u16; 2],
        flags: Vec<u8>,
        members: Vec<u32>,
    }
    let row = projected_record(&Lanes {
        id: String::new(),
        raw: b"\x07\0Karl".to_vec(),
        code_page: b"\xc4\xe5\xf2\xe0\xeb\xfc".to_vec(),
        units: "Деталь".encode_utf16().collect(),
        rows: vec![vec![1, 0], b"Karl".to_vec()],
        name_units: [75, 97],
        flags: vec![0, 1, 2, 1],
        members: vec![65, 66, 67, 200, 201, 202],
    });
    assert_eq!(
        row,
        cadmpeg_core::json!({
            "id": "synthetic:s:record#1",
            "raw": [0, 0, 0, 0, 0, 0],
            "code_page": [0, 0, 0, 0, 0, 0],
            "units": [0, 0, 0, 0, 0, 0],
            "rows": [[1, 0], [0, 0, 0, 0]],
            "name_units": [0, 0],
            "flags": [0, 1, 2, 1],
            "members": [65, 66, 67, 200, 201, 202],
        })
    );
}

#[test]
fn a_text_that_its_record_repeats_as_code_units_is_replaced_in_both_places() {
    #[derive(serde::Deserialize)]
    struct Wire {
        id: String,
        code_units: Vec<u16>,
        value: String,
    }
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(try_from = "Wire")]
    struct Property {
        id: String,
        code_units: Vec<u16>,
        value: String,
    }
    impl TryFrom<Wire> for Property {
        type Error = &'static str;
        fn try_from(wire: Wire) -> Result<Self, Self::Error> {
            if !wire
                .value
                .encode_utf16()
                .eq(wire.code_units.iter().copied())
            {
                return Err("code_units disagrees with value");
            }
            Ok(Self {
                id: wire.id,
                code_units: wire.code_units,
                value: wire.value,
            })
        }
    }
    for text in ["Karl's part", "Деталь"] {
        let row = projected_record(&Property {
            id: String::new(),
            code_units: text.encode_utf16().collect(),
            value: text.into(),
        });
        assert_ne!(row["value"], text);
        let read: Property = cadmpeg_core::serde_erase::json::from_value(row).unwrap();
        assert_ne!(read.value, text);
    }
}

#[test]
fn every_key_of_a_private_map_gets_its_own_replacement() {
    let mut value = cadmpeg_core::json!([
        {"bom_properties": {"Part": 1}},
        {"bom_properties": {"Author": 2, "Part": 3}},
    ]);
    let mut replacements = BTreeMap::new();
    sanitize(
        &mut value,
        "",
        "",
        false,
        SanitizeTarget::Neutral(&Tokens::default()),
        &mut replacements,
    );
    let maps: Vec<_> = (0..2)
        .map(|index| value[index]["bom_properties"].as_object().unwrap())
        .collect();
    let numbers = |map: &serde_json::Map<String, Value>| {
        map.values()
            .filter_map(Value::as_u64)
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(numbers(maps[0]), BTreeSet::from([1]));
    assert_eq!(numbers(maps[1]), BTreeSet::from([2, 3]));
    assert!(!value.to_string().contains("Author"));
}

#[test]
fn integer_attributes_that_spell_text_are_cleared() {
    fn numbers(value: &Value) -> Vec<u64> {
        match value {
            Value::Array(items) => items.iter().flat_map(numbers).collect(),
            Value::Object(fields) => fields.values().flat_map(numbers).collect(),
            value => value.as_u64().into_iter().collect(),
        }
    }

    let mut value = cadmpeg_core::json!({"attributes": [{"values": [
        {"kind": "integer", "value": 75}, {"kind": "integer", "value": 97},
        {"kind": "integer", "value": 114}, {"kind": "integer", "value": 108},
    ]}, {"values": [{"kind": "integer", "value": 5}, {"kind": "integer", "value": 7}]}]});
    sanitize(
        &mut value,
        "",
        "",
        false,
        SanitizeTarget::Neutral(&Tokens::default()),
        &mut BTreeMap::new(),
    );
    assert_eq!(numbers(&value["attributes"][0]), [0; 4]);
    assert_eq!(numbers(&value["attributes"][1]), [5, 7]);
}

#[test]
fn non_private_native_guid_and_digit_strings_are_redacted() {
    let guid = "12345678-1234-1234-1234-123456789abc";
    let serial = "987654321";
    let id = "synthetic:s:record#1";
    let token_path = "/kind";
    let value = cadmpeg_core::json!({
        "ir_version": crate::document::IR_VERSION,
        "native": {
            "synthetic": {
                "rows": [
                    {
                        "id": id,
                        "kind": "line",
                        "guid": guid,
                        "other_guid": guid,
                        "serial": serial,
                    }
                ]
            }
        }
    });
    let fields = NativeFields::from([(
        id.into(),
        RecordFields {
            tokens: BTreeSet::from([token_path.into()]),
            ..RecordFields::new()
        },
    )]);
    let (stripped, _) = strip(value, vec![id.into()], &fields, &BTreeMap::new(), None).unwrap();
    let row = &stripped["native"]["synthetic"]["rows"][0];
    assert_eq!(row["kind"], "line");
    assert_ne!(row["guid"], guid);
    assert!(is_guid_hyphenated(row["guid"].as_str().unwrap()));
    assert_eq!(row["guid"], row["other_guid"]);
    assert_ne!(row["serial"], serial);
    let dumped = stripped.to_string();
    assert!(!dumped.contains(guid));
    assert!(!dumped.contains(serial));
}

#[test]
fn a_well_formed_guid_is_replaced_and_a_constant_guid_is_kept() {
    const CLASS_GUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Wire {
        id: String,
        source_asset: String,
        class_id: String,
    }
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(try_from = "Wire")]
    struct GuidRecord {
        id: String,
        source_asset: String,
        class_id: String,
    }
    impl TryFrom<Wire> for GuidRecord {
        type Error = &'static str;
        fn try_from(wire: Wire) -> Result<Self, Self::Error> {
            if wire.source_asset == ZERO_GUID || !is_guid_hyphenated(&wire.source_asset) {
                return Err("source_asset must be a non-zero hyphenated GUID");
            }
            if wire.class_id != CLASS_GUID {
                return Err("class_id must match constant GUID");
            }
            Ok(Self {
                id: wire.id,
                source_asset: wire.source_asset,
                class_id: wire.class_id,
            })
        }
    }
    let asset = "11111111-2222-4333-8444-555555555555";
    let row = projected_record(&GuidRecord {
        id: String::new(),
        source_asset: asset.into(),
        class_id: CLASS_GUID.into(),
    });
    assert_ne!(row["source_asset"], asset);
    assert_eq!(row["class_id"], CLASS_GUID);
    let reloaded: GuidRecord = cadmpeg_core::serde_erase::json::from_value(row).unwrap();
    assert_ne!(reloaded.source_asset, asset);
    assert_eq!(reloaded.class_id, CLASS_GUID);
}

#[test]
fn a_native_path_under_an_unknown_key_is_replaced_even_when_reader_refuses_probes() {
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Wire {
        id: String,
        source_file: String,
        external_ref: String,
    }
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(try_from = "Wire")]
    struct ExactPathRecord(Wire);
    impl TryFrom<Wire> for ExactPathRecord {
        type Error = &'static str;
        fn try_from(wire: Wire) -> Result<Self, Self::Error> {
            if wire.source_file != "/private/secret/project.f3d"
                || wire.external_ref != "outside.stp"
            {
                return Err("expected exact path");
            }
            Ok(Self(wire))
        }
    }
    let row = projected_record(&ExactPathRecord(Wire {
        id: String::new(),
        source_file: "/private/secret/project.f3d".into(),
        external_ref: "outside.stp".into(),
    }));
    let dumped = row.to_string();
    assert!(!dumped.contains("secret"));
    assert!(!dumped.contains("project.f3d"));
    assert!(!dumped.contains("outside.stp"));
}

#[test]
fn guid_variants_are_replaced_and_reload_while_constants_stay() {
    const CLASS_GUID: &str = "{AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE}";
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Wire {
        id: String,
        braced: String,
        prefixed: String,
        upper_v4: String,
        class_id: String,
    }
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(try_from = "Wire")]
    struct VariantRecord {
        id: String,
        braced: String,
        prefixed: String,
        upper_v4: String,
        class_id: String,
    }
    fn is_v4_upper(guid: &str) -> bool {
        is_guid_hyphenated(guid)
            && guid.as_bytes()[14] == b'4'
            && matches!(guid.as_bytes()[19], b'8' | b'9' | b'A' | b'B')
            && !guid.bytes().any(|b| b.is_ascii_lowercase())
    }
    impl TryFrom<Wire> for VariantRecord {
        type Error = &'static str;
        fn try_from(wire: Wire) -> Result<Self, Self::Error> {
            let braced = wire
                .braced
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .ok_or("braced")?;
            if !is_guid_hyphenated(braced) {
                return Err("braced");
            }
            let prefixed = wire.prefixed.strip_prefix("urn:uuid:").ok_or("prefix")?;
            if !is_guid_hyphenated(prefixed) {
                return Err("prefixed");
            }
            if !is_v4_upper(&wire.upper_v4) {
                return Err("upper_v4");
            }
            if wire.class_id != CLASS_GUID {
                return Err("class_id");
            }
            Ok(Self {
                id: wire.id,
                braced: wire.braced,
                prefixed: wire.prefixed,
                upper_v4: wire.upper_v4,
                class_id: wire.class_id,
            })
        }
    }
    let row = projected_record(&VariantRecord {
        id: String::new(),
        braced: "{11111111-2222-4333-8444-55555555555a}".into(),
        prefixed: "urn:uuid:11111111-2222-4333-8444-55555555555a".into(),
        upper_v4: "11111111-2222-4333-8444-55555555555A".into(),
        class_id: CLASS_GUID.into(),
    });
    let dumped = row.to_string();
    assert!(!dumped.contains("11111111-2222-4333-8444-55555555555a"));
    assert!(!dumped.contains("11111111-2222-4333-8444-55555555555A"));
    assert_eq!(row["class_id"], CLASS_GUID);
    let reloaded: VariantRecord = cadmpeg_core::serde_erase::json::from_value(row).unwrap();
    assert_eq!(reloaded.class_id, CLASS_GUID);
}
