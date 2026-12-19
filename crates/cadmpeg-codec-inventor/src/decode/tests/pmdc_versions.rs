// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::loss::InventorLossCode;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, primary_envelope_fixture_with_design_version,
};
use crate::InventorCodec;

/// The ratio parameter graph with the content-header stamps that its segment
/// major version stores after the parameter's `source_index`.
fn stamped_ratio_parameter_records(stamps: &[i32]) -> [([u8; 16], Vec<u8>); 6] {
    let mut records = crate::design::ratio_parameter_records();
    let parameter = &mut records[3].1;
    let stamp_bytes: Vec<u8> = stamps
        .iter()
        .flat_map(|stamp| stamp.to_le_bytes())
        .collect();
    parameter.splice(22..22, stamp_bytes);
    records
}

fn decode_at(version: u8, stamps: &[i32]) -> DecodeResult {
    let source = primary_envelope_fixture_with_design_version(
        &acis_sphere_kernel_stream(21_800),
        &stamped_ratio_parameter_records(stamps),
        version,
    );
    InventorCodec
        .decode(
            &mut std::io::Cursor::new(&source),
            &DecodeOptions::default(),
        )
        .expect("synthetic design envelope decodes")
}

fn parameter_names(decoded: &DecodeResult) -> Vec<&str> {
    decoded
        .ir()
        .design
        .parameters
        .iter()
        .filter_map(|parameter| parameter.name.as_ref())
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .collect()
}

fn version_unread_losses(decoded: &DecodeResult) -> Vec<&cadmpeg_ir::report::loss::LossNote> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == InventorLossCode::RsePmDcVersionUnread.kind())
        .collect()
}

#[test]
fn segment_major_versions_23_and_24_read_the_one_stamp_header() {
    for version in [23, 24] {
        let decoded = decode_at(version, &[-1]);
        assert_eq!(parameter_names(&decoded), ["ratio"], "version {version}");
        assert!(
            version_unread_losses(&decoded).is_empty(),
            "version {version}: {:#?}",
            decoded.report().losses
        );
    }
}

#[test]
fn segment_major_versions_25_through_27_read_the_two_stamp_header() {
    for version in [25, 26, 27] {
        let decoded = decode_at(version, &[-1, -1]);
        assert_eq!(parameter_names(&decoded), ["ratio"], "version {version}");
        assert!(
            version_unread_losses(&decoded).is_empty(),
            "version {version}: {:#?}",
            decoded.report().losses
        );
    }
}

#[test]
fn a_pmdc_segment_version_without_a_grammar_reports_its_unread_records() {
    let version = 14;
    let decoded = decode_at(version, &[-1, -1]);
    assert!(parameter_names(&decoded).is_empty(), "version {version}");
    let unread = version_unread_losses(&decoded);
    let [loss] = unread.as_slice() else {
        panic!(
            "version {version}: one version loss: {:#?}",
            decoded.report().losses
        )
    };
    assert!(
        loss.message
            .contains(&format!("segment major version {version}"))
            && loss.message.contains("6 stored record(s)"),
        "version {version}: {}",
        loss.message
    );
}

#[test]
fn a_version_11_segment_without_class_offset_words_retains_its_records() {
    let decoded = decode_at(11, &[-1, -1]);
    assert!(parameter_names(&decoded).is_empty(), "version 11");
    assert!(
        version_unread_losses(&decoded).is_empty(),
        "version 11 has a record grammar: {:#?}",
        decoded.report().losses
    );
    let retained = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == InventorLossCode::RsePmDcRecordUnread.kind())
        .count();
    assert_eq!(
        retained,
        1,
        "version 11: one retained-records loss: {:#?}",
        decoded.report().losses
    );
}
