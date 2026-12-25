// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::products::{GeneralTolerance, LinearGeneral, LinearGeneralClass};
use cadmpeg_ir::scalar::PositiveReal;

use super::{from_binary, from_text, Record};
use crate::test_support::general_tolerance::{
    binary_record, text_record, text_standard, text_tables, BINARY_LINEAR, BINARY_NULL_TABLES,
    TEXT_ANGULAR, TEXT_LINEAR,
};

fn read(text: &str) -> Option<Result<Record, &'static str>> {
    let persistence =
        crate::legacy::scan(text.as_bytes(), std::iter::once(0..text.len())).expect("text scans");
    from_text(&persistence)
}

/// What `record` states in a millimetre model.
fn state(
    record: Option<Result<Record, &'static str>>,
) -> (Option<GeneralTolerance>, Vec<&'static str>) {
    record
        .expect("record present")
        .expect("record reads")
        .state(PositiveReal::new(1.0))
}

#[test]
fn unread_length_unit_omits_only_the_linear_rule() {
    let record = read(&text_record(TEXT_LINEAR, TEXT_ANGULAR, &text_standard("0")));
    let (stated, unstated) = record.expect("present").expect("reads").state(None);
    let stated = stated.expect("angular rule");
    assert_eq!(stated.linear, None);
    assert!(stated.angular.is_some());
    assert_eq!(unstated, ["the model's length unit is unread"]);
}

#[test]
fn edited_iso_table_states_no_linear_rule() {
    let edited = |class| {
        let rest = text_standard("1") + &text_tables(class, Some("3FB,BFB"));
        state(read(&text_record(TEXT_LINEAR, TEXT_ANGULAR, &rest)))
    };
    for class in [1, 4, -2] {
        let (stated, unstated) = edited(class);
        assert_eq!(stated.expect("angular rule").linear, None);
        assert_eq!(
            unstated,
            ["the stored class table is not ISO 2768-1 table 1"]
        );
    }
    assert_eq!(
        edited(0).0.expect("rule").linear,
        Some(LinearGeneral::Iso2768(LinearGeneralClass::Fine))
    );
}

/// Both fields absent is an older record. A field that is present and does not
/// read refuses the linear rule and leaves the angular rule.
#[test]
fn a_standard_is_absent_or_reads() {
    let (stated, unstated) = state(read(&text_record(TEXT_LINEAR, TEXT_ANGULAR, "")));
    let stated = stated.expect("both rules");
    assert!(matches!(stated.linear, Some(LinearGeneral::ByDecimals(_))));
    assert!(stated.angular.is_some());
    assert!(unstated.is_empty());

    let null_tables = "@iso_tol_tbls_ptr 7 0\n2 7 NULL\n";
    for rest in [
        null_tables.to_owned(),
        text_tables(1, None),
        text_standard("x"),
        text_standard("2"),
        text_standard("0") + "2 6 0\n",
        text_standard("0") + "@standard 6 2\n",
        "@standard 6 2\n2 6 3FF\n".to_owned(),
        "2 6 0\n".to_owned(),
        text_standard("1"),
        text_standard("1") + null_tables,
        text_standard("1") + "@iso_tol_tbls_ptr 7 0\n2 7 ->\n@class 8 1\n3 8 x\n",
    ] {
        let (stated, unstated) = state(read(&text_record(TEXT_LINEAR, TEXT_ANGULAR, &rest)));
        let stated = stated.expect("angular rule");
        assert_eq!(stated.linear, None, "{rest}");
        assert!(stated.angular.is_some(), "{rest}");
        assert_eq!(unstated.len(), 1, "{rest}");
    }
}

#[test]
fn malformed_absent_and_repeated_binary_records() {
    for linear in [
        &b"\xf8\x06\x18\xe7\x05"[..],
        b"\xf8\x07\xe7\x07",
        b"\xf8\x07\x18\xe7\x07",
        b"\xf8\x07\x18\xe7\x00\x18\xe7\x05",
        b"\xf8\x07\x03\xe7\x06",
    ] {
        let bytes = binary_record(b"", linear, 0, BINARY_NULL_TABLES);
        assert_eq!(
            from_binary([bytes.as_slice()]),
            Some(Err("its fields do not read")),
            "{linear:02x?}"
        );
    }
    let bytes = binary_record(b"", BINARY_LINEAR, 0, BINARY_NULL_TABLES);
    assert_eq!(
        from_binary([bytes.as_slice(), bytes.as_slice()]),
        Some(Err("the model stores more than one record"))
    );
    for length in 18..bytes.len() - BINARY_NULL_TABLES.len() {
        let cut = from_binary([&bytes[..length]]).expect("record present");
        assert!(
            cut.map_or(true, |record| record.linear.is_err()),
            "{length}"
        );
    }
    assert_eq!(from_binary([&b""[..]]), None);
    for null in [
        &b"\xe0\x00tol_default_ptr\0\xe1"[..],
        b"\xe0\x00tol_default_ptr\0\xf1\xe1",
    ] {
        assert_eq!(from_binary([null]), None);
    }
}
