// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::units::UnitSymbol;

use super::{property_sets, unit_system, Property, Value};
use crate::loss::SolidEdgeLossCode;
use crate::test_support::{property_set, property_set_of_form, RecordValue};

fn sets(bytes: &[u8]) -> Vec<super::PropertySet> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("valid property set");
    let sets = property_sets(&ctx, bytes);
    ctx.finish_session().expect("valid property set");
    sets
}

fn units(length: u32, angle: u32) -> Vec<u8> {
    property_set(
        2,
        &[
            ("DefaultDistancePrimary", RecordValue::Word(2, length)),
            ("DefaultDistancePrecision", RecordValue::Word(2, 2)),
            ("DefaultAnglePrimary", RecordValue::Word(2, angle)),
            ("StorePreview", RecordValue::Word(6, 1)),
            ("StepValue", RecordValue::Real(0.01)),
            ("PartStyle", RecordValue::Word(1, 5)),
        ],
    )
}

#[test]
fn property_set_walks_every_value_type() {
    let found = sets(&units(61, 357));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].index, 2);
    assert_eq!(found[0].properties.len(), 6);
    assert_eq!(
        found[0].properties[4],
        Property {
            name: "StepValue".into(),
            value: Value::Real(0.01),
        }
    );
    assert_eq!(found[0].properties[5].value, Value::Word(5));
}

#[test]
fn length_and_angle_codes_select_the_unit_system() {
    let lengths = [
        (59, UnitSymbol::M),
        (60, UnitSymbol::Nm),
        (61, UnitSymbol::Mm),
        (62, UnitSymbol::Cm),
        (63, UnitSymbol::Km),
        (64, UnitSymbol::In),
        (361, UnitSymbol::In),
        (65, UnitSymbol::Ft),
        (360, UnitSymbol::Ft),
        (66, UnitSymbol::Yd),
        (67, UnitSymbol::Mi),
    ];
    let angles = [
        (77, UnitSymbol::Rad),
        (78, UnitSymbol::Deg),
        (357, UnitSymbol::Deg),
        (79, UnitSymbol::Arcmin),
        (358, UnitSymbol::Arcmin),
        (80, UnitSymbol::Arcsec),
        (359, UnitSymbol::Arcsec),
        (81, UnitSymbol::Grad),
    ];
    for (code, unit) in lengths {
        for (angle, angle_unit) in angles {
            let mut losses = Vec::new();
            let system =
                unit_system(&sets(&units(code, angle)), &mut losses).expect("valid property set");
            assert_eq!(system.length, unit);
            assert_eq!(system.angle, Some(angle_unit));
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                SolidEdgeLossCode::SettingsNotTransferred.note("").code
            );
        }
    }
}

#[test]
fn unit_without_neutral_symbol_is_a_loss() {
    for code in [68, 69, 70, 71, 72, 74, 76] {
        let mut losses = Vec::new();
        assert!(unit_system(&sets(&units(code, 357)), &mut losses).is_none());
        assert_eq!(losses.len(), 2);
        assert_eq!(losses[1].code.local_code(), "units.not-neutral");
    }
}

#[test]
fn unknown_unit_code_is_a_loss() {
    let mut losses = Vec::new();
    assert!(unit_system(&sets(&units(1000, 357)), &mut losses).is_none());
    assert_eq!(losses.len(), 2);
    assert_eq!(losses[1].code.local_code(), "units.code-unknown");
}

#[test]
fn an_unread_angle_unit_keeps_the_length_unit() {
    let mut losses = Vec::new();
    let system = unit_system(&sets(&units(61, 1000)), &mut losses).expect("length unit transfers");
    assert_eq!(system.length, UnitSymbol::Mm);
    assert_eq!(system.angle, None);
    assert_eq!(losses.len(), 2);
    assert_eq!(losses[1].code.local_code(), "units.code-unknown");
}

#[test]
fn an_absent_angle_record_keeps_the_length_unit() {
    let bytes = property_set(2, &[("DefaultDistancePrimary", RecordValue::Word(2, 61))]);
    let mut losses = Vec::new();
    let system = unit_system(&sets(&bytes), &mut losses).expect("length unit transfers");
    assert_eq!(system.length, UnitSymbol::Mm);
    assert_eq!(system.angle, None);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "units.unread");
}

#[test]
fn malformed_set_is_skipped_and_a_later_set_is_read() {
    // A set whose second record has an unknown value type does not walk;
    // the following set still yields the unit system.
    let mut bytes = property_set(
        1,
        &[
            ("First", RecordValue::Word(2, 0)),
            ("Second", RecordValue::Word(9, 0)),
        ],
    );
    bytes.extend(units(64, 77));
    let found = sets(&bytes);
    assert_eq!(found.len(), 1);
    let mut losses = Vec::new();
    let system = unit_system(&found, &mut losses).expect("valid property set");
    assert_eq!(
        (system.length, system.angle),
        (UnitSymbol::In, Some(UnitSymbol::Rad))
    );
}

#[test]
fn only_the_set_with_index_2_states_the_document_units() {
    // §2.2: the set with index 2 stores the document units. An earlier set
    // with another index that stores the same record names does not.
    let mut bytes = property_set(
        1,
        &[
            ("DefaultDistancePrimary", RecordValue::Word(2, 64)),
            ("DefaultAnglePrimary", RecordValue::Word(2, 77)),
        ],
    );
    bytes.extend(units(61, 357));
    let found = sets(&bytes);
    assert_eq!(found.len(), 2);
    let mut losses = Vec::new();
    let system = unit_system(&found, &mut losses).expect("valid property set");
    assert_eq!(
        (system.length, system.angle),
        (UnitSymbol::Mm, Some(UnitSymbol::Deg))
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        SolidEdgeLossCode::SettingsNotTransferred.note("").code
    );
}

#[test]
fn a_set_with_another_index_states_no_document_units() {
    let bytes = property_set(
        1,
        &[
            ("DefaultDistancePrimary", RecordValue::Word(2, 61)),
            ("DefaultAnglePrimary", RecordValue::Word(2, 357)),
        ],
    );
    let mut losses = Vec::new();
    assert!(unit_system(&sets(&bytes), &mut losses).is_none());
    assert_eq!(losses[0].code.local_code(), "units.unread");
}

#[test]
fn unread_units_name_what_is_absent() {
    let length = [("DefaultDistancePrimary", RecordValue::Word(2, 61))];
    let angle = [("DefaultAnglePrimary", RecordValue::Word(2, 357))];
    let mut elsewhere = property_set(5, &length);
    elsewhere.extend(property_set(1, &length));
    elsewhere.extend(property_set(5, &length));
    for (bytes, reason) in [
        (
            property_set(2, &angle),
            "the PSMcluster0 property set with index 2 stores no DefaultDistancePrimary code",
        ),
        (
            property_set(1, &angle),
            "PSMcluster0 has no complete property set with index 2, and no other complete set stores DefaultDistancePrimary",
        ),
        (
            elsewhere,
            "PSMcluster0 has no complete property set with index 2; DefaultDistancePrimary is stored at index 1, 5",
        ),
    ] {
        let mut losses = Vec::new();
        assert!(unit_system(&sets(&bytes), &mut losses).is_none());
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "units.unread");
        assert_eq!(
            losses[0].message,
            format!("{reason}; the document unit system is not transferred")
        );
    }
}

#[test]
fn truncated_set_yields_no_set() {
    let bytes = units(61, 357);
    assert!(sets(&bytes[..bytes.len() - 3]).is_empty());
}

#[test]
fn a_name_field_can_be_longer_than_its_name() {
    for fill in ["\0", "\0\0\0\0\0\0"] {
        let bytes = property_set(
            2,
            &[
                (
                    &format!("DefaultDistancePrimary{fill}"),
                    RecordValue::Word(2, 64),
                ),
                (
                    &format!("DefaultAnglePrimary{fill}"),
                    RecordValue::Word(2, 357),
                ),
            ],
        );
        let mut losses = Vec::new();
        let system = unit_system(&sets(&bytes), &mut losses).expect("valid property set");
        assert_eq!(system.length, UnitSymbol::In);
        assert!(losses.is_empty());
    }
}

#[test]
fn text_after_the_end_of_a_name_yields_no_set() {
    let bytes = property_set(
        2,
        &[("DefaultDistancePrimary\0x", RecordValue::Word(2, 64))],
    );
    assert!(sets(&bytes).is_empty());
}

#[test]
fn missing_length_record_is_a_loss() {
    let bytes = property_set(2, &[("DefaultAnglePrimary", RecordValue::Word(2, 357))]);
    let mut losses = Vec::new();
    assert!(unit_system(&sets(&bytes), &mut losses).is_none());
    assert_eq!(losses[0].code.local_code(), "units.unread");
}

#[test]
fn set_form_does_not_change_the_record_grammar() {
    for form in [0, 1, 2] {
        let bytes = property_set_of_form(
            form,
            2,
            &[
                ("DefaultDistancePrimary", RecordValue::Word(2, 62)),
                ("DefaultAnglePrimary", RecordValue::Word(2, 357)),
            ],
        );
        let mut losses = Vec::new();
        let system = unit_system(&sets(&bytes), &mut losses).expect("valid property set");
        assert_eq!(system.length, UnitSymbol::Cm);
        assert!(losses.is_empty());
    }
}

#[test]
fn omitted_unit_settings_have_one_loss_per_set() {
    let names = [
        "DefaultDistanceSecondary",
        "DefaultDistanceTertiary",
        "DefaultDistancePrecision",
        "DefaultAngleSecondary",
        "DefaultAngleTertiary",
        "DefaultAnglePrecision",
    ];
    for omitted in names
        .map(|name| vec![name])
        .into_iter()
        .chain([names.to_vec()])
    {
        let mut records = vec![
            ("DefaultDistancePrimary", RecordValue::Word(2, 61)),
            ("DefaultAnglePrimary", RecordValue::Word(2, 357)),
        ];
        records.extend(
            omitted
                .iter()
                .map(|name| (*name, RecordValue::Word(2, 345))),
        );
        let mut losses = Vec::new();
        let system = unit_system(&sets(&property_set(2, &records)), &mut losses)
            .expect("primary units transfer");
        assert_eq!(system.length, UnitSymbol::Mm);
        assert_eq!(system.angle, Some(UnitSymbol::Deg));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            SolidEdgeLossCode::SettingsNotTransferred.note("").code
        );
        for name in omitted {
            assert!(losses[0].message.contains(name));
        }
        assert!(!losses[0].message.contains("345"));
    }
}

/// Builds a type-5 property record whose value is `text` padded with
/// `pad_units` extra UTF-16LE NUL code units.
fn text_record(name: &str, raw_value: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let name_units: Vec<u8> = name
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    out.extend_from_slice(&u32::try_from(name_units.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&name_units);
    out.extend_from_slice(&0_u32.to_le_bytes()); // identifier
    out.extend_from_slice(&0_u32.to_le_bytes()); // flag
    out.extend_from_slice(&5_u32.to_le_bytes()); // type 5 string
    out.extend_from_slice(&u32::try_from(raw_value.len()).unwrap().to_le_bytes());
    out.extend_from_slice(raw_value);
    out
}

fn utf16_padded(text: &str, pad_units: usize) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::repeat_n(0, pad_units))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn property_set_raw(index: u32, records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0x5151_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&index.to_le_bytes());
    out.extend_from_slice(&u32::try_from(records.len()).unwrap().to_le_bytes());
    for record in records {
        out.extend_from_slice(record);
    }
    out
}

#[test]
fn type_five_string_records_allow_walking_to_later_unit_records() {
    let style_raw = utf16_padded("Example (mm)", 3);
    let label_raw = utf16_padded("Café", 1);
    let records = vec![
        text_record("StyleName", &style_raw),
        text_record("FrameLabel", &label_raw),
        text_record("EmptyField", &[]),
    ];
    let tail = property_set(
        2,
        &[
            ("DefaultDistancePrimary", RecordValue::Word(2, 64)),
            ("DefaultAnglePrimary", RecordValue::Word(2, 357)),
        ],
    );
    // Append the two unit records after the three text records in one set.
    let mut set_bytes = property_set_raw(2, &records);
    let count = u32::try_from(records.len() + 2).unwrap();
    set_bytes[12..16].copy_from_slice(&count.to_le_bytes());
    set_bytes.extend_from_slice(&tail[16..]);

    let found = sets(&set_bytes);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].properties.len(), 5);
    assert_eq!(
        found[0].properties[0],
        Property {
            name: "StyleName".into(),
            value: Value::Text("Example (mm)".into()),
        }
    );
    assert_eq!(
        found[0].properties[1],
        Property {
            name: "FrameLabel".into(),
            value: Value::Text("Café".into()),
        }
    );
    assert_eq!(
        found[0].properties[2],
        Property {
            name: "EmptyField".into(),
            value: Value::Text(String::new()),
        }
    );
    let mut losses = Vec::new();
    let system = unit_system(&found, &mut losses).expect("units past type-5 records transfer");
    assert_eq!(
        (system.length, system.angle),
        (UnitSymbol::In, Some(UnitSymbol::Deg))
    );
    assert!(losses.is_empty());
}

#[test]
fn malformed_type_five_string_records_reject_the_set() {
    let odd = vec![b'A', 0, 0];
    let no_nul = utf16_padded("abc", 0);
    let trailing = utf16_padded("a\0b", 1);
    for bad in [odd, no_nul, trailing] {
        let bytes = property_set_raw(2, &[text_record("StyleName", &bad)]);
        assert!(sets(&bytes).is_empty());
    }
}
