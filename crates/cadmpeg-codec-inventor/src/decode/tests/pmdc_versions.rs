// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::loss::InventorLossCode;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, primary_envelope_fixture_with_design_version,
};
use crate::InventorCodec;

/// The ratio parameter graph with the two content-header stamps that segment
/// major versions from 25 store after the parameter's `source_index`.
fn stamped_ratio_parameter_records() -> [([u8; 16], Vec<u8>); 6] {
    let mut records = crate::design::ratio_parameter_records();
    let parameter = &mut records[3].1;
    let stamps = [-1_i32, -1].iter().flat_map(|stamp| stamp.to_le_bytes());
    parameter.splice(22..22, stamps);
    records
}

fn decode_at(version: u8) -> DecodeResult {
    let source = primary_envelope_fixture_with_design_version(
        &acis_sphere_kernel_stream(21_800),
        &stamped_ratio_parameter_records(),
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

#[test]
fn segment_major_versions_25_through_27_read_the_two_stamp_header() {
    for version in [25, 26, 27] {
        let decoded = decode_at(version);
        assert_eq!(parameter_names(&decoded), ["ratio"], "version {version}");
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .all(|loss| loss.code != InventorLossCode::RsePmDcVersionUnread.kind()),
            "version {version}: {:#?}",
            decoded.report().losses
        );
    }
}

#[test]
fn a_pmdc_segment_version_without_a_grammar_reports_its_unread_records() {
    let decoded = decode_at(24);
    assert!(parameter_names(&decoded).is_empty());
    let unread = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == InventorLossCode::RsePmDcVersionUnread.kind())
        .collect::<Vec<_>>();
    let [loss] = unread.as_slice() else {
        panic!("one version loss: {:#?}", decoded.report().losses)
    };
    assert!(
        loss.message.contains("segment major version 24")
            && loss.message.contains("6 stored record(s)"),
        "{}",
        loss.message
    );
}
