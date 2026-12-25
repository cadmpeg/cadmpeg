// SPDX-License-Identifier: Apache-2.0

use crate::test_support::zip_fixture::manifest_archive;

use super::super::decode_parameters;
use super::typed_parameter_record;
use crate::design::test_support::parameter_record;
use crate::test_support::zip_fixture::with_scan;

#[test]
fn decode_keeps_the_first_frame_of_a_record_index_when_it_sets_the_opaque_flag() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bulk =
        super::compact_owned_parameter_record(37, 2, "1", "TangencyWeight", None, "d2", 1.0);
    bulk[41 + 4 + 2] = 1;
    bulk.extend_from_slice(&super::compact_owned_parameter_record(
        37,
        2,
        "2",
        "TangencyWeight",
        None,
        "d2",
        2.0,
    ));
    let archive = manifest_archive(&[(stream, &bulk)]);
    let decoded = with_scan(&archive, decode_parameters).unwrap();
    let [weight] = decoded.parameters.as_slice() else {
        panic!("one parameter for the record index");
    };
    assert_eq!(weight.expression(), "1");
    assert_eq!(weight.evaluated_value().get(), 1.0);
    assert!(decoded.unparsed.is_empty());
}

#[test]
fn decode_reports_typed_parameter_frames_that_match_no_grammar() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bulk = typed_parameter_record(537, Some(536), "AlongDistance");
    let mut rejected = typed_parameter_record(541, Some(540), "AlongDistance");
    rejected[81 + 4 + 2 * "3 mm".len()] = 7;
    bulk.extend_from_slice(&rejected);
    let archive = manifest_archive(&[(stream, &bulk)]);
    let decoded = with_scan(&archive, decode_parameters).unwrap();
    let [parameter] = decoded.parameters.as_slice() else {
        panic!("expected the one well-formed typed parameter");
    };
    assert_eq!(parameter.record_index, 537);
    let [unparsed] = decoded.unparsed.as_slice() else {
        panic!("expected one stream with unparsed typed parameter frames");
    };
    assert_eq!(unparsed.stream, stream);
    assert_eq!(unparsed.frames.len(), 1);
}

/// An owned discriminated parameter at `record_index` with the given trailer.
fn discriminated_trailer_frame(source_kind: &str, record_index: u32, trailer: &[u8]) -> Vec<u8> {
    let mut frame = parameter_record(Some(0x5d), "1", source_kind, None, "d4", 1.0);
    frame[7..11].copy_from_slice(&record_index.to_le_bytes());
    let expression_end = 46 + 4 + 2;
    frame.splice(expression_end..expression_end + 9, trailer.iter().copied());
    frame
}

#[test]
fn decode_reports_discriminated_trailers_that_set_the_driven_flag() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let fixture = |record_index, trailer: &[u8]| {
        discriminated_trailer_frame("Linear Dimension-2", record_index, trailer)
    };
    let mut bulk = fixture(71, &[0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    bulk.extend_from_slice(&fixture(72, &[0; 10]));
    bulk.extend_from_slice(&fixture(73, &[0, 0, 0, 0, 0, 1, 0, 0, 0]));
    let archive = manifest_archive(&[(stream, &bulk)]);
    let decoded = with_scan(&archive, decode_parameters).unwrap();

    let driven = decoded
        .parameters
        .iter()
        .map(|parameter| (parameter.record_index, parameter.flags().driven))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        driven,
        std::collections::BTreeMap::from([(71, true), (72, false), (73, true)])
    );
    assert!(decoded.trailer_flags.is_empty());
    let [flagged] = decoded.driven_flags.as_slice() else {
        panic!("one driven flag report");
    };
    assert_eq!(flagged.stream, stream);
    assert_eq!(flagged.count, 2);
}
