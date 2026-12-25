// SPDX-License-Identifier: Apache-2.0
//! The header flag at offset 21 of a discriminated parameter record.

use super::*;

/// A `Thickness` parameter with the null owner, family discriminator `6`,
/// the ten-byte expression trailer of zero bytes, and header flag `flag`.
fn thickness(flag: u8) -> Vec<u8> {
    let mut frame = parameter_record(None, "2.50 mm", "Thickness", Some("mm"), "d1", 0.25);
    frame[21] = flag;
    frame[22..26].copy_from_slice(&6u32.to_le_bytes());
    let expression_end = 36 + 4 + 2 * "2.50 mm".len();
    frame.splice(expression_end..expression_end + 9, [0; 10]);
    frame
}

#[test]
fn the_discriminated_form_reads_either_header_flag() {
    for flag in [0, 1] {
        let parsed = super::super::parse_design_parameter(&thickness(flag))
            .expect("no decode error")
            .expect("Thickness parameter");
        assert_eq!(parsed.header_flag, flag == 1);
        let parameter = parse_design_parameter_record(&thickness(flag)).expect("record");
        assert_eq!(parameter.source_kind().as_str(), "Thickness");
        assert_eq!(parameter.name(), "d1");
        assert_eq!(parameter.owner_record_index(), None);
        assert_ne!(parameter.kind(), DesignParameterKind::User);
        assert_eq!(
            parameter
                .family_discriminator()
                .map(|field| field.value.code()),
            Some(6)
        );
        assert_eq!(parameter.unit().map(|unit| unit.value.as_str()), Some("mm"));
        assert!((parameter.evaluated_value().get() - 0.25).abs() < 1e-12);
    }
}

/// The same parameter in the wide form, with the eleven-byte trailer.
fn wide_thickness(flag: u8) -> Vec<u8> {
    let mut frame = thickness(flag);
    frame.splice(22..22, [0; 4]);
    let expression_end = 40 + 4 + 2 * "2.50 mm".len();
    frame.splice(expression_end..expression_end + 10, [0; 11]);
    frame
}

#[test]
fn the_wide_form_reads_either_header_flag() {
    for flag in [0, 1] {
        let parsed = super::super::parse_design_parameter(&wide_thickness(flag))
            .expect("no decode error")
            .expect("wide Thickness parameter");
        assert_eq!(parsed.header_flag, flag == 1);
        let parameter = parse_design_parameter_record(&wide_thickness(flag)).expect("record");
        assert_eq!(parameter.source_kind().as_str(), "Thickness");
        assert_eq!(parameter.name(), "d1");
        assert_eq!(parameter.owner_record_index(), None);
        let discriminator = parameter.family_discriminator();
        assert_eq!(
            discriminator.map(|field| (field.value.code(), field.offset)),
            Some((6, 26))
        );
    }
    let mut frame = wide_thickness(1);
    frame[23] = 1;
    assert!(parse_design_parameter_record(&frame).is_none());
}

#[test]
fn a_header_flag_other_than_zero_or_one_matches_no_grammar() {
    assert!(parse_design_parameter_record(&thickness(2)).is_none());
    assert!(parse_design_parameter_record(&wide_thickness(2)).is_none());
}

#[test]
fn a_set_header_flag_closes_no_compact_form() {
    let mut frame =
        compact_owned_parameter_record(428, 9, "3.40 mm", "HoleDiameter", Some("mm"), "d9", 0.34);
    assert!(parse_design_parameter_record(&frame).is_some());
    frame[21] = 1;
    assert!(parse_design_parameter_record(&frame).is_none());
}

/// The header flag of a parameter is set where a sheet-metal rule holds it.
#[test]
fn a_thickness_parameter_that_a_rule_holds_has_no_uninterpreted_header_flag() {
    use crate::test_support::sheet_metal_rule::{Rule, ALLOWANCE_GUID, RULE_GUID};

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    for (record, version, charged) in [(62_u32, 0, false), (62, 1, false), (63, 1, true)] {
        for mut bulk in [thickness(1), wide_thickness(1)] {
            bulk[7..11].copy_from_slice(&record.to_le_bytes());
            Rule::new(version).write(&mut bulk);
            let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
                &[
                    (
                        "B0556F58-EE09-46A7-B18F-E296F48E5B13",
                        "",
                        3,
                        "CommonData",
                        &[19],
                    ),
                    (RULE_GUID, "", version, "Fusion", &[60]),
                    (ALLOWANCE_GUID, "", 0, "Fusion", &[61]),
                ],
                &[],
            );
            let archive = design_stream_archive(stream, &bulk, &metadata);
            let decoded = with_scan(&archive, decode_parameters).unwrap();
            let [parameter] = decoded.parameters.as_slice() else {
                panic!("one parameter");
            };
            assert_eq!(parameter.record_index, record);
            assert_eq!(
                decoded
                    .header_flags
                    .iter()
                    .map(|flags| flags.count)
                    .sum::<usize>(),
                usize::from(charged),
                "record {record}, version {version}"
            );
        }
    }
}
