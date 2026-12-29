// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::wire;

use crate::test_support::build_prt_raw;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::unknown::part::Cause::{self, Undecoded, Unreadable};

use crate::container::{self, Layout, UnknownLayout};
use crate::loss::CreoLossCode;
use crate::CreoCodec;

use super::{IntegerPayload, NumericPayload, ObjectPayload, PrincipalUnitSystem};

#[test]
fn serialized_offset_ids_preserve_legacy_wire_text() {
    for (id, expected) in [
        (
            super::serialized_object_node_id(123),
            "\"creo:legacy_ascii:object#123\"",
        ),
        (
            super::SerializedOffsetId {
                namespace: "legacy_ascii",
                kind: "integer",
                offset: 123,
            },
            "\"creo:legacy_ascii:integer#123\"",
        ),
        (
            super::SerializedOffsetId {
                namespace: "legacy_family",
                kind: "driver_table",
                offset: 123,
            },
            "\"creo:legacy_family:driver_table#123\"",
        ),
    ] {
        assert_eq!(
            json::to_string(&id).expect("serialize offset identity"),
            expected
        );
    }
}

mod numeric_admission;
mod string_admission;
use super::scan;

#[test]
fn a_row_read_by_overlapping_scopes_keeps_the_parent_one_of_them_assigns() {
    let data = b"@obj 1 0\n@val 2 1\n0 1 ->\n1 2 5\n";
    let object = 18;
    let value = 25;
    let persistence = scan(data, [0..data.len(), 9..data.len()])
        .expect("the fixture states every scope inside its own bytes");

    let rows = &persistence.integer_values.rows;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!((row.offset, row.parent), (value, Some(object)));
    }
    assert_eq!(persistence.objects.len(), 1);
    assert_eq!(persistence.objects[0].offset, object);
}

#[test]
fn model_name_prefers_root_solid_over_null_view_placeholder() {
    let data = b"@Solid 1 0\n@model_name 2 10\n0 1 ->\n1 2 ROOT\n\
@View 3 0\n@model_name 4 10\n0 3 ->\n1 4 NULL\n";
    let persistence = crate::test_support::legacy_persistence(data);
    let expected_offset = data
        .windows(b"1 2 ROOT".len())
        .position(|window| window == b"1 2 ROOT")
        .expect("model name value");

    assert_eq!(
        persistence.model_name(),
        Some(("ROOT".to_string(), expected_offset))
    );
}

#[test]
fn model_name_withholds_conflicting_root_identities() {
    let data = b"@Solid 1 0\n@model_name 2 10\n0 1 ->\n1 2 FIRST\n\
@Solid 3 0\n@model_name 4 10\n0 3 ->\n1 4 SECOND\n";
    let second_scope = data
        .windows(b"@Solid 3".len())
        .position(|window| window == b"@Solid 3")
        .expect("second scope");
    let persistence = scan(data, [0..second_scope, second_scope..data.len()])
        .expect("the fixture states every scope inside its own bytes");

    assert_eq!(persistence.model_name(), None);
}

#[test]
fn model_name_reads_the_basic_data_root_and_not_a_dependency() {
    let data = b"@P_object 1 0\n@depend 2 0\n@model_name 3 10\n0 1 ->\n1 2 ->\n2 3 CLAMP\n\
@Sld_BasicData 4 0\n0 4 ->\n1 3 FRAME\n";
    let persistence = crate::test_support::legacy_persistence(data);

    assert_eq!(
        persistence.model_name().map(|(name, _)| name),
        Some("FRAME".to_string())
    );
}

#[test]
fn a_dependency_name_never_names_the_model() {
    let data = b"@P_object 1 0\n@depend 2 0\n@model_name 3 10\n0 1 ->\n1 2 ->\n2 3 CLAMP\n";
    let persistence = crate::test_support::legacy_persistence(data);

    assert_eq!(persistence.model_name(), None);
    assert_eq!(persistence.first_source_model_name(), None);
}

#[test]
fn legacy_unit_array_supplies_length_scale_when_principal_scalar_is_absent() {
    let factor = 0.393_700_787_401_574_8_f64;
    let data = format!(
        r"@Solid 1 0
@unit_arr 2 0
@type 3 1
@unit_type 4 1
@factor 5 2
@name 6 10
0 1 ->
1 2 [1]
2 2 ->
3 3 11
3 4 0
3 5 {factor_bits:016X}
3 6 CM
",
        factor_bits = factor.to_bits()
    );
    let persistence = crate::test_support::legacy_persistence(data.as_bytes());

    assert_eq!(
        persistence
            .principal_unit_system()
            .and_then(PrincipalUnitSystem::length_scale_mm)
            .map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(10.0)
    );
}

#[test]
fn legacy_unit_array_conflict_withholds_length_scale() {
    let factor = 0.393_700_787_401_574_8_f64;
    let data = format!(
        r"@Solid 1 0
@unit_arr 2 0
@type 3 1
@unit_type 4 1
@factor 5 2
@name 6 10
0 1 ->
1 2 [1]
2 2 ->
3 3 11
3 4 0
3 5 {factor_bits:016X}
3 5 {other_factor_bits:016X}
3 6 CM
",
        factor_bits = factor.to_bits(),
        other_factor_bits = (factor * 2.0).to_bits()
    );
    let persistence = crate::test_support::legacy_persistence(data.as_bytes());

    assert_eq!(persistence.principal_unit_system(), None);
}

#[test]
fn array_completeness_wire_retains_continuation_failures() {
    let data = b"@names 1 10\n0 1 [1]\n$header\n1 1 value\n\
        @other 2 10\n0 2 [1]\n1 2 value\n$child\n";
    let persistence = crate::test_support::legacy_persistence(data);
    assert_eq!(persistence.incomplete_string_arrays().count(), 0);
    assert_eq!(persistence.unresolved_string_value_count(), 2);
    assert_eq!(
        json::to_value(&persistence.string_values[0].payload).unwrap(),
        cadmpeg_core::json!({"form": "array", "dimensions": [1],
            "values": [{"form": "utf8", "text": "value"}], "complete": false})
    );
    assert_eq!(
        json::to_value(&persistence.string_values[1].payload).unwrap(),
        cadmpeg_core::json!({"form": "array", "dimensions": [1],
            "values": [], "complete": false})
    );
    let payload = ObjectPayload::Array {
        dimensions: vec![1, 2],
        elements: vec!["first".into(), "second".into()],
    };
    assert_eq!(
        json::to_value(payload).unwrap(),
        cadmpeg_core::json!({
            "form": "array", "dimensions": [1, 2], "elements": ["first", "second"],
            "complete": true
        })
    );
}

#[test]
fn legacy_principal_unit_sets_the_source_length_scale() {
    let data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
        @root 28 0\n1 28 ->\n\
        @principal_sys_units 25 10\n2 25 Inch lbm Second (Pro/E Default)\n\
        @rel_accuracy 26 2\n2 26 3FF\n\
        @feat_id 27 1\n2 27 42\n\
        @encoded 29 10\n2 29 \xE9\n\
        #END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n";

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("legacy unit decode");
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["principal_unit"], "inLbmS");
    assert_eq!(source.attributes["source_length_scale_mm"], "25.4");
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_principal_unit_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_real_scalar_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_real_element_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_integer_scalar_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_object_arrow_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_string_scalar_count"],
        2
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_string_element_count"],
        2
    );
    assert_eq!(
        wire::coverage(result.report())["undecoded_legacy_string_encoding_count"],
        1
    );
    let reals = &result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Creo namespace")
        .arenas()["legacy_real_values"];
    assert_eq!(reals.len(), 1);
    assert_eq!(
        reals[0].field("name"),
        Some(cadmpeg_core::json!("rel_accuracy"))
    );
    assert_eq!(
        reals[0].field("payload"),
        Some(cadmpeg_core::json!({"form": "scalar", "value": 1.0}))
    );
    let integers = &result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Creo namespace")
        .arenas()["legacy_integer_values"];
    assert_eq!(integers.len(), 1);
    assert_eq!(
        integers[0].field("name"),
        Some(cadmpeg_core::json!("feat_id"))
    );
    assert_eq!(
        integers[0].field("payload"),
        Some(cadmpeg_core::json!({"form": "scalar", "value": 42}))
    );
    let objects = &result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Creo namespace")
        .arenas()["legacy_objects"];
    assert_eq!(objects.len(), 1);
    assert_eq!(
        integers[0].field("parent"),
        Some(cadmpeg_core::json!(objects[0].id()))
    );
    let strings = &result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Creo namespace")
        .arenas()["legacy_string_values"];
    assert_eq!(strings.len(), 2);
    let principal = strings
        .iter()
        .find(|record| record.field("name") == Some(cadmpeg_core::json!("principal_sys_units")))
        .expect("principal-unit string");
    let encoded = strings
        .iter()
        .find(|record| record.field("name") == Some(cadmpeg_core::json!("encoded")))
        .expect("encoded string");
    assert_eq!(
        principal.field("payload"),
        Some(cadmpeg_core::json!({
            "form": "scalar",
            "value": {
                "form": "utf8",
                "text": "Inch lbm Second (Pro/E Default)"
            }
        }))
    );
    assert_eq!(
        encoded.field("payload"),
        Some(cadmpeg_core::json!({
            "form": "scalar",
            "value": {"form": "bytes", "bytes": "e9"}
        }))
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == CreoLossCode::LegacyStringEncodingRetained.kind())
            .count(),
        1
    );
}

#[test]
fn legacy_numbered_numeric_families_emit_exact_native_values() {
    let data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
        @root 1 0\n@five 2 5\n@five_array 3 5\n@six 4 6\n@six_array 5 6\n\
        @seven 6 7\n@nine 7 9\n@eleven 8 11\n0 1 ->\n1 2 2700\n\
        1 3 [3]\n$0,2*144\n1 4 400\n1 5 [2][2]\n$3FF,3*0\n1 6 7\n\
        1 7 [4]\n$0,67108864,2*1\n1 8 [1]\n2 8 14633\n\
        #END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n";

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("legacy numbered numeric decode");
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_5_scalar_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_5_array_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_5_element_count"],
        4
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_6_scalar_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_6_array_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_6_element_count"],
        5
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_7_scalar_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_9_array_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_11_array_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_11_element_count"],
        1
    );

    let native = result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Creo namespace");
    assert_eq!(native.arenas()["legacy_type_5_values"].len(), 2);
    assert_eq!(native.arenas()["legacy_type_6_values"].len(), 2);
    assert_eq!(native.arenas()["legacy_type_7_values"].len(), 1);
    assert_eq!(native.arenas()["legacy_type_9_values"].len(), 1);
    assert_eq!(native.arenas()["legacy_type_11_values"].len(), 1);
    assert_eq!(
        native.arenas()["legacy_type_6_values"]
            .iter()
            .find(|record| record.field("name") == Some(cadmpeg_core::json!("six")))
            .and_then(|record| record.field("payload")),
        Some(cadmpeg_core::json!({"form": "scalar", "value": 2.0}))
    );
    assert_eq!(
        native.arenas()["legacy_type_11_values"][0].field("payload"),
        Some(cadmpeg_core::json!({
            "form": "array",
            "dimensions": [1],
            "runs": [{"count": 1, "value": 14633}]
        }))
    );
    assert_eq!(
        native.arenas()["legacy_type_11_values"][0].field("parent"),
        Some(cadmpeg_core::json!(
            native.arenas()["legacy_objects"][0].id()
        ))
    );
}

#[test]
fn legacy_type_3_and_type_4_emit_exact_scalar_bytes() {
    let data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
        @root 1 0\n@three_null 2 3\n@three_text 3 3\n@four 4 4\n0 1 ->\n\
        1 2 NULL\n1 3 texture-name\n1 4 NULL\n#END_OF_P_OBJECT\n\
        #Pro/ENGINEER  TM  Version H-01-21\n";

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("legacy type-3/type-4 decode");
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_3_scalar_count"],
        2
    );
    assert_eq!(
        wire::coverage(result.report())["decoded_legacy_type_4_scalar_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_type_3_value_count"],
        0
    );
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_type_4_value_count"],
        0
    );

    let native = result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Creo namespace");
    assert_eq!(native.arenas()["legacy_type_3_values"].len(), 2);
    assert_eq!(native.arenas()["legacy_type_4_values"].len(), 1);
    assert_eq!(
        native.arenas()["legacy_type_3_values"][0].field("payload"),
        Some(cadmpeg_core::json!({"form": "null"}))
    );
    assert_eq!(
        native.arenas()["legacy_type_3_values"][1].field("payload"),
        Some(cadmpeg_core::json!({"form": "utf8", "text": "texture-name"}))
    );
    assert_eq!(
        native.arenas()["legacy_type_4_values"][0].field("payload"),
        Some(cadmpeg_core::json!({"form": "utf8", "text": "NULL"}))
    );
    assert_eq!(
        native.arenas()["legacy_type_4_values"][0].field("parent"),
        Some(cadmpeg_core::json!(
            native.arenas()["legacy_objects"][0].id()
        ))
    );
}

#[test]
fn incomplete_legacy_values_are_reported() {
    let data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
        @values 7 2\n0 7 [2]\n$0\n\
        @ids 8 1\n0 8 [2]\n$1\n\
        @objects 9 0\n0 9 [2]\n1 9 ->\n\
        @future 10 0\n0 10 token\n\
        @names 11 10\n0 11 [2]\n1 11 only\n\
        @continued 12 10\n0 12 first\n$second\n\
        @type_three_continued 13 3\n0 13 first\n$second\n\
        @type_four_bytes 14 4\n0 14 \xff\n\
        #END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n";

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("legacy incomplete-array decode");
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_real_value_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_integer_value_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["incomplete_legacy_object_array_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_object_value_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["incomplete_legacy_string_array_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_string_value_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["unresolved_legacy_type_3_value_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["undecoded_legacy_type_4_encoding_count"],
        1
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code.taxonomy() == cadmpeg_ir::report::loss::LossTaxonomy::RecordNotTyped
            })
            .count(),
        3
    );
    let given_up = |cause: Cause, text: &str| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cause.kind() && loss.message.contains(text))
            .count()
    };
    assert_eq!(
        given_up(Unreadable, "the legacy type-2 array's run counts"),
        1
    );
    assert_eq!(
        given_up(Unreadable, "the legacy type-1 array's run counts"),
        1
    );
    assert_eq!(
        given_up(Undecoded, "the legacy type-3 or type-4 value row"),
        1
    );
    assert_eq!(given_up(Undecoded, "the legacy type-10 scalar row"), 1);
    for (code, kind, row) in [
        (
            CreoLossCode::LegacyByteStringEncodingRetained,
            "type_4",
            b"0 14 \xff".as_slice(),
        ),
        (
            CreoLossCode::LegacyObjectArrayIncomplete,
            "object",
            b"0 9 [2]",
        ),
        (
            CreoLossCode::LegacyObjectPayloadUndefined,
            "object",
            b"0 10 token",
        ),
        (
            CreoLossCode::LegacyStringArrayIncomplete,
            "string",
            b"0 11 [2]",
        ),
    ] {
        let offset = cadmpeg_core::bytes::find(data, row).expect("the stored row");
        let named = result.report().losses.iter().filter(|loss| {
            let record = format!("creo:legacy_ascii:{kind}#{offset}");
            loss.code == code.kind() && loss.message.ends_with(&format!(": {record}"))
        });
        assert_eq!(named.count(), 1, "{code:?}");
    }
}

#[test]
fn legacy_value_rows_split_by_the_rule_they_break() {
    let data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
        @header_only 7 2\n0 7 [2]\n\
        @non_finite 8 2\n0 8 7FF\n\
        @bad_hex 9 2\n0 9 zz\n\
        @bad_int 10 1\n0 10 12x\n\
        @continued_child 11 1\n0 11 [1]\n1 11 4\n$5\n\
        @two_children 12 1\n0 12 [1]\n1 12 4\n1 12 5\n\
        #END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n";

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("legacy value-row decode");
    let given_up = |cause: Cause, text: &str| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cause.kind() && loss.message.contains(text))
            .count()
    };
    assert_eq!(given_up(Undecoded, "the legacy type-2 value row"), 1);
    assert_eq!(given_up(Unreadable, "the legacy type-2"), 1);
    assert_eq!(
        given_up(
            Unreadable,
            "the legacy type-2 scalar row is not one through sixteen uppercase hexadecimal digits"
        ),
        1
    );
    assert_eq!(
        given_up(
            Unreadable,
            "the legacy type-1 scalar row is not a signed decimal 32-bit integer"
        ),
        1
    );
    assert_eq!(given_up(Undecoded, "the legacy type-1 value row"), 1);
    assert_eq!(
        given_up(Unreadable, "the legacy type-1 array's run counts"),
        1
    );
    assert_eq!(given_up(Unreadable, "the legacy type-1"), 2);
}

#[test]
fn numeric_array_headers_without_element_rows_are_empty_arrays() {
    let rows = b"@integers 7 1\n0 7 [2]\n\
        @single 8 1\n0 8 [1]\n\
        @type_5 9 5\n0 9 [3]\n\
        @type_7 10 7\n0 10 [2][2]\n\
        @type_9 11 9\n0 11 [1]\n\
        @type_11 12 11\n0 12 [4]\n\
        @real 13 2\n0 13 [3][2]\n\
        @type_6 14 6\n0 14 [1]\n";
    let persistence = scan(rows, std::iter::once(0..rows.len()))
        .expect("the fixture states every scope inside its own bytes");
    let empty = |dimensions: &[u32]| NumericPayload::<i32>::Empty {
        dimensions: dimensions.to_vec(),
    };
    let integers = &persistence.integer_values;
    assert!(integers.unresolved.is_empty());
    assert_eq!(
        integers
            .rows
            .iter()
            .map(|row| row.payload.clone())
            .collect::<Vec<_>>(),
        [empty(&[2]), empty(&[1])]
    );
    macro_rules! assert_one_empty {
        ($values:expr, $element:ty, $dimensions:expr) => {{
            let values = &$values;
            assert!(values.unresolved.is_empty());
            let [row] = values.rows.as_slice() else {
                panic!("one row: {}", values.rows.len());
            };
            assert_eq!(
                row.payload,
                NumericPayload::<$element>::Empty {
                    dimensions: $dimensions.to_vec(),
                }
            );
            assert_eq!(row.payload.element_count(), 0);
        }};
    }
    assert_one_empty!(persistence.type_5_values, u32, [3]);
    assert_one_empty!(persistence.type_7_values, u32, [2, 2]);
    assert_one_empty!(persistence.type_9_values, u32, [1]);
    assert_one_empty!(persistence.type_11_values, u32, [4]);

    assert_one_empty!(persistence.real_values, super::Real, [3, 2]);
    assert_one_empty!(persistence.type_6_values, super::Real, [1]);

    let mut data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n".to_vec();
    data.extend_from_slice(rows);
    data.extend_from_slice(b"#END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n");
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("legacy value-row decode");
    let losses = &result.report().losses;
    assert!(
        losses
            .iter()
            .all(|loss| !cadmpeg_ir::unknown::part::gives_up(&loss.code)),
        "{losses:#?}"
    );
}

#[test]
fn legacy_ascii_toc_is_authoritative_for_named_section_extents() {
    let mut data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
        #END_OF_P_OBJECT\n"
        .to_vec();
    let banner_offset = data.len();
    data.extend_from_slice(
        b"#Pro/ENGINEER  TM  Version H-01-21\n@Toc 52 0\n0 52 ->\n\
          @entry 53 10\n1 53 [2]\n",
    );
    let section = b"#BasicData\n@field 1 1\n0 1 4\n#FakeSection\nembedded";
    let row_tail = format!(" {:08x} 0 983####\n2 53 ####\n", section.len());
    let relative_offset =
        data.len() + b"2 53 BasicData ".len() + 8 + row_tail.len() - banner_offset;
    data.extend_from_slice(format!("2 53 BasicData {relative_offset:08x}{row_tail}").as_bytes());
    let section_offset = data.len();
    data.extend_from_slice(section);

    let scan = container::scan_bytes_ok(data);

    assert!(matches!(scan.framing.layout, Layout::LegacyAscii(_)));
    assert_eq!(scan.framing.sections.len(), 1);
    assert_eq!(scan.framing.sections[0].name(), "BasicData");
    assert_eq!(scan.framing.sections[0].offset(), section_offset);
    assert_eq!(scan.framing.sections[0].length(), section.len());
    let persistence = &scan
        .framing
        .layout
        .legacy_ascii()
        .expect("legacy framing")
        .persistence;
    assert_eq!(persistence.scopes.len(), 2);
    assert_eq!(persistence.declaration_count(), 3);
    assert_eq!(persistence.value_count(), 5);
}

#[test]
fn incomplete_or_payload_embedded_p_object_does_not_select_legacy_ascii_layout() {
    let incomplete = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n@P_object 1 0\n".to_vec();
    assert_eq!(
        container::scan_bytes_ok(incomplete).framing.layout,
        Layout::Unknown(UnknownLayout::NoDiscriminant)
    );
    let empty_schema = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT \n\
        #END_OF_P_OBJECT\n#Pro/ENGINEER";
    assert_eq!(
        container::scan_bytes_ok(empty_schema).framing.layout,
        Layout::Unknown(UnknownLayout::NoDiscriminant)
    );

    let embedded = build_prt_raw(
        "c",
        &[(
            "VisibGeom",
            b"#P_OBJECT 6\n#END_OF_P_OBJECT\n#Pro/ENGINEER".to_vec(),
        )],
    );
    assert_eq!(
        container::scan_bytes_ok(embedded).framing.layout,
        Layout::Unknown(UnknownLayout::NoDiscriminant)
    );
}

#[test]
fn numeric_array_withholds_child_at_maximum_depth() {
    let data = b"@value 1 1\n4294967295 1 [1]\n4294967295 1 7\n";
    let persistence =
        scan(data, std::iter::once(0..data.len())).expect("maximum-depth fixture is admitted");
    assert_eq!(
        persistence
            .integer_values
            .rows
            .iter()
            .map(|row| row.payload.clone())
            .collect::<Vec<_>>(),
        [
            IntegerPayload::Empty {
                dimensions: vec![1]
            },
            IntegerPayload::Scalar { value: 7 }
        ]
    );
    assert!(persistence.integer_values.unresolved.is_empty());
}

#[test]
fn scan_counts_orphaned_continuation_lines() {
    let data = b"$1,2,3\n@value 1 1\n$4\n0 1 7\n";
    let persistence = scan(data, std::iter::once(0..data.len())).expect("valid scope");
    assert_eq!(persistence.unresolved_value_count(), 2);
}

#[test]
fn principal_unit_system_accepts_identical_repeated_records() {
    let data = b"@Solid 1 0\n@principal_sys_units 2 10\n0 1 ->\n1 2 millimeter Newton Second (mmNs)\n1 2 millimeter Newton Second (mmNs)\n";
    let persistence = crate::test_support::legacy_persistence(data);
    assert_eq!(
        persistence.principal_unit_system(),
        Some(PrincipalUnitSystem::MillimeterNewtonSecond)
    );
}

#[test]
fn model_name_rejects_case_insensitive_null_placeholder() {
    let data = b"@Solid 1 0\n@model_name 2 10\n0 1 ->\n1 2 null\n@Other 3 0\n0 3 ->\n1 2 PART1\n";
    let persistence = crate::test_support::legacy_persistence(data);
    assert_eq!(
        persistence.model_name().map(|(name, _)| name),
        Some("PART1".to_string())
    );
    assert_eq!(
        persistence.first_source_model_name().map(|(name, _)| name),
        Some("PART1".to_string())
    );

    let conflicting = b"@Solid 1 0\n@model_name 2 10\n0 1 ->\n1 2 null\n\
        @Other 3 0\n0 3 ->\n1 2 PART1\n@Other2 4 0\n0 4 ->\n1 2 PART2\n";
    let conflicting = crate::test_support::legacy_persistence(conflicting);
    assert_eq!(conflicting.model_name(), None);
    assert_eq!(
        conflicting.first_source_model_name().map(|(name, _)| name),
        Some("PART1".to_string())
    );
}

#[test]
fn numeric_array_joins_child_rows_only_for_extent_one() {
    let data = b"@value 1 1\n0 1 [2]\n1 1 7\n1 1 8\n";
    let persistence = scan(data, std::iter::once(0..data.len())).expect("valid scope");
    assert_eq!(
        persistence
            .integer_values
            .rows
            .iter()
            .map(|row| row.payload.clone())
            .collect::<Vec<_>>(),
        [
            IntegerPayload::Empty {
                dimensions: vec![2]
            },
            IntegerPayload::Scalar { value: 7 },
            IntegerPayload::Scalar { value: 8 },
        ]
    );
    assert!(persistence.integer_values.unresolved.is_empty());
}
