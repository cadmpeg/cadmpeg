// SPDX-License-Identifier: Apache-2.0
use super::decode;
use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_test_support::EditableDecodeResult;

/// A part that holds only metadata has no native records, so this checks the
/// neutral model alone.
fn assert_valid(result: &EditableDecodeResult) {
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

fn basic(density: f64, flag: u8, unit: &[u8], material: &[u8]) -> Vec<u8> {
    let mut bytes =
        b"\xe0\x00Sld_BasicText\0\xe3\xe0\x00gen_mass_prop_data\0\xe3\xe0\x02density\0\xed"
            .to_vec();
    bytes.extend_from_slice(&density.to_be_bytes());
    bytes.extend_from_slice(b"\xe0\x05init_dens\0");
    bytes.push(flag);
    bytes.extend_from_slice(
        b"\xe0\x02rel_density\0\x18\xe0\x05init_rel_dens\0\x00\xe0\x0amat_name_ptr\0",
    );
    bytes.extend_from_slice(material);
    bytes.push(0);
    bytes.extend_from_slice(b"\xe0\x00unit_arr\0\xf8\x03\xf7\x08\xfb\xe2\xe0\x01type\0\x0b\xe0\x02factor\0\x0f\xe0\x0aname\0");
    bytes.extend_from_slice(unit);
    bytes.push(0);
    bytes.extend_from_slice(b"\xe0\x01unit_type\0\x00\xf7\x08\xe2\x0c\x0fKILOGRAM\0\x01\xe2\x0d\x0fSECS\0\x02\xe0\x00p_unit_info\0\xe1");
    bytes
}
fn neutral(kind: u8, value: &[u8], unit: &[u8]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00attributes\0\xf4\x05\xf8\x01\xf7\x01\xfb\xe3\xe0\x0aname\0PART_NUMBER\0\xe0\x00value\0\xe2\xe0\x01type\0".to_vec();
    bytes.push(kind);
    bytes.extend_from_slice(match kind {
        0x32 => b"\xe0\x02value(d_val)\0",
        0x33 => b"\xe0\x0avalue(s_val)\0",
        _ => b"\xe0\x01value(i_val)\0",
    });
    bytes.extend_from_slice(value);
    bytes.extend_from_slice(
        b"\xe0\x01ref_id\0\xf1\xf6\xe0\x01ref_type\0\x02\xe0\x0aref_name\0\xe1\xe0\x0aunit\0",
    );
    bytes.extend_from_slice(unit);
    bytes.push(0);
    bytes.extend_from_slice(b"\xe0\x01designated\0\x01\xf1\xf7\x01");
    bytes
}
#[test]
fn density_uses_only_a_set_flag_and_known_stored_unit_names() {
    for (flag, unit, expected, assumed, unresolved) in [
        (1, &b"CM"[..], Some(0.002), true, false),
        (0, &b"CM"[..], None, false, false),
        (1, &b"custom"[..], None, false, true),
    ] {
        let decoded = decode(build_prt(
            "metadata",
            &[
                ("BasicText", basic(2.0, flag, unit, b"steel")),
                ("NeuPrtSld", neutral(0x33, b"item\0", b"")),
            ],
        ));
        assert_valid(&decoded);
        let material = decoded
            .ir()
            .model
            .physical_materials
            .first()
            .expect("named material");
        assert_eq!(material.name.as_deref(), Some("steel"));
        assert_eq!(
            material.density.map(cadmpeg_ir::scalar::PositiveReal::get),
            expected
        );
        assert!(decoded.ir().model.mass_properties.is_empty());
        let has = |code: CreoLossCode| {
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.kind())
        };
        assert_eq!(has(CreoLossCode::MetadataDensityFlagAssumed), assumed);
        assert_eq!(has(CreoLossCode::MetadataUnitUnresolved), unresolved);
        assert!(has(CreoLossCode::MetadataUnread));
    }
}
#[test]
fn system_material_and_undecoded_text_do_not_create_a_material_name() {
    for name in [&b"PTC_SYSTEM_MTRL_PROPS"[..], &b"\xff"[..]] {
        let decoded = decode(build_prt(
            "metadata",
            &[("BasicText", basic(0.0, 0, b"MM", name))],
        ));
        assert!(decoded.ir().model.physical_materials.is_empty());
        assert!(decoded.ir().model.mass_properties.is_empty());
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::MetadataUnread.kind()),
            name == b"\xff"
        );
    }
}

#[test]
fn a_mass_record_gives_no_raw_attribute_and_a_stored_result_gives_one_note() {
    let calculated = |revision: u8, measure: u8| {
        let mut bytes =
            b"\xe0\x00Sld_BasicText\0\xe3\xe0\x00p_calc_obj_mp\0\xe3\xe0\x01revnum\0".to_vec();
        bytes.push(revision);
        bytes.extend_from_slice(b"\xe0\x00mass\0\xe2\xe0\x01attr\0\x00\xe0\x02value\0");
        bytes.push(measure);
        bytes.extend_from_slice(b"\xe0\x00volume\0\xe2\xf7\x05\x01\xf7\x06");
        bytes.push(measure);
        bytes.extend_from_slice(b"\xe0\x00unit_arr\0\xf8\x03\xf7\x08\xfb\xe2\xe0\x0aname\0MM\0\xe0\x01unit_type\0\x00\xf7\x08\xe2KILOGRAM\0\x01\xe2SECS\0\x02\xe0\x00p_unit_info\0\xe1");
        bytes
    };
    for (revision, measure, noted) in [(0xf6, 0x18, 0), (0x03, 0x18, 1), (0x03, 0x0f, 1)] {
        let decoded = decode(build_prt(
            "metadata",
            &[
                ("BasicText", calculated(revision, measure)),
                ("NeuPrtSld", neutral(0x33, b"item\0", b"")),
            ],
        ));
        assert_valid(&decoded);
        assert!(decoded.ir().model.mass_properties.is_empty());
        assert!(!decoded
            .ir()
            .model
            .attributes
            .iter()
            .any(|attribute| attribute.id.as_str().starts_with("creo:metadata:")));
        assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), noted);
    }
}

#[test]
fn an_incomplete_unit_record_does_not_enable_a_density_conversion() {
    let mut bytes = basic(2.0, 1, b"MM", b"steel");
    let marker = b"\xe0\x00p_unit_info\0";
    let end = bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .unwrap();
    bytes.truncate(end);
    let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
    assert_eq!(
        decoded
            .ir()
            .model
            .physical_materials
            .first()
            .unwrap()
            .density,
        None
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::MetadataDensityFlagAssumed.kind()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::MetadataUnread.kind()));
}

fn notes(decoded: &EditableDecodeResult, code: CreoLossCode) -> Vec<&LossNote> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .collect()
}

#[test]
fn only_a_complete_unit_array_sets_mass_and_time_units() {
    use cadmpeg_ir::design::units::UnitSymbol;
    for complete in [true, false] {
        let mut bytes = basic(2.0, 1, b"CM", b"steel");
        if !complete {
            let marker = b"\xe0\x00p_unit_info\0";
            let end = bytes
                .windows(marker.len())
                .position(|window| window == marker)
                .unwrap();
            bytes.truncate(end);
        }
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        let units = decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .find_map(|definition| definition.units.as_ref());
        assert_eq!(
            units.and_then(|units| units.mass),
            complete.then_some(UnitSymbol::Kg)
        );
        assert_eq!(
            units.and_then(|units| units.time),
            complete.then_some(UnitSymbol::S)
        );
    }
}

#[test]
fn an_unread_root_reports_loss_and_a_read_root_keeps_its_material() {
    for readable in [true, false] {
        let bytes = if readable {
            basic(0.0, 0, b"MM", b"steel")
        } else {
            b"unread".to_vec()
        };
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        assert_eq!(
            decoded.ir().model.physical_materials.len(),
            usize::from(readable)
        );
        assert!(!notes(&decoded, CreoLossCode::MetadataUnread).is_empty());
    }
}

#[test]
fn a_material_name_must_contain_a_non_space_character() {
    for (name, accepted) in [(&b"steel"[..], true), (&b" \t"[..], false)] {
        let decoded = decode(build_prt(
            "metadata",
            &[("BasicText", basic(0.0, 0, b"MM", name))],
        ));
        assert_valid(&decoded);
        assert_eq!(
            decoded.ir().model.physical_materials.len(),
            usize::from(accepted)
        );
        assert!(!notes(&decoded, CreoLossCode::MetadataUnread).is_empty());
    }
}

#[test]
fn unrelated_density_and_value_fields_do_not_replace_part_density_or_state_a_mass_result() {
    for unrelated in [false, true] {
        let mut bytes = basic(2.0, 1, b"MM", b"steel");
        if unrelated {
            let marker = b"\xe0\x00unit_arr\0";
            let start = bytes
                .windows(marker.len())
                .position(|window| window == marker)
                .unwrap();
            bytes.splice(
                start..start,
                b"\xe0\x00other\0\xe3\xe0\x02density\0\x0f\xe0\x02value\0\x0f"
                    .iter()
                    .copied(),
            );
            // The three added fields move the unit array from field 8 to field 11.
            for at in start..bytes.len() - 1 {
                if bytes[at..at + 2] == [0xf7, 0x08] {
                    bytes[at + 1] = 0x0b;
                }
            }
        }
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        assert_eq!(
            decoded
                .ir()
                .model
                .physical_materials
                .first()
                .unwrap()
                .density
                .map(cadmpeg_ir::scalar::PositiveReal::get),
            Some(2.0)
        );
        assert_eq!(notes(&decoded, CreoLossCode::MetadataUnread).len(), 1);
    }
}

#[test]
fn a_unit_row_does_not_reuse_the_previous_rows_name() {
    for named in [true, false] {
        let mut bytes = b"\xe0\x00Sld_BasicText\0\xe3\xe0\x00unit_arr\0\xf8\x03\xf7\x02\xfb\xe2\xe0\x0aname\0MM\0\xe0\x01unit_type\0\x00\xf7\x02\xe2".to_vec();
        bytes.extend_from_slice(if named { b"KILOGRAM\0" } else { b"\xf7\x04" });
        bytes.extend_from_slice(b"\x01\xf7\x02\xe2\xf7\x03SECS\0\x02\xe0\x00p_unit_info\0\xe1");
        let decoded = decode(build_prt("metadata", &[("BasicText", bytes)]));
        assert_valid(&decoded);
        assert_eq!(
            notes(&decoded, CreoLossCode::MetadataUnitUnresolved).is_empty(),
            named
        );
    }
}
