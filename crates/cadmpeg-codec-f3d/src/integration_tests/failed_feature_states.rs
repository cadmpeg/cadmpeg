// SPDX-License-Identifier: Apache-2.0
//! The loss of a feature whose status record stores the word of a failed
//! computation.

use std::io::Cursor;

use cadmpeg_core::decode::{index_from_u64, View};
use cadmpeg_f3d_native::bytes::{local_reference_target, PLAIN_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::ids::{native_stream, stream_entry_name};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use super::configuration_wire::replaced;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::native_fixture::{decode_full, f3d_native};
use crate::test_support::zip_fixture::with_scan;
use crate::F3dCodec;

const SOURCE: &[u8] = include_bytes!("../../../../corpus/f3d/combine_tools_n3.f3d");
/// The place of the status word in a record without references.
const STATUS_WORD: usize = 29;

/// [`SOURCE`] with `word` in the status record of one feature, and that
/// feature.
fn with_status(word: u32) -> (Vec<u8>, FeatureId) {
    let decoded = decode_full(SOURCE);
    let design = &decoded.ir().design;
    let feature = design.evaluations[1]
        .of
        .feature()
        .expect("the state after a feature");
    let feature = design
        .features
        .iter()
        .find(|candidate| candidate.id == *feature)
        .expect("the evaluated feature");
    let native = feature.native_ref.as_ref().expect("the scope").as_str();
    let scopes = f3d_native(decoded.ir()).design_parameter_scopes;
    let scope = scopes
        .iter()
        .find(|scope| scope.id == native)
        .expect("the scope of the feature");
    let entry = stream_entry_name(native_stream(native).unwrap()).unwrap();
    let mut bulk = with_scan(SOURCE, |scan| scan.entry_bytes(&entry).unwrap().to_vec());
    let flags = index_from_u64(scope.tail_flags.expect("the tail flags").no_result_offset).unwrap();
    let record = [flags, flags - 1]
        .into_iter()
        .find_map(|end| local_reference_target(&bulk, end - PLAIN_LOCAL_REFERENCE_LEN, false))
        .expect("the status record");
    let at = indexed_record_offsets_for_test(&bulk).offsets(record)[0] + STATUS_WORD;
    assert_eq!(View::u32_le_at(&bulk, at), Some(0));
    bulk[at..at + 4].copy_from_slice(&word.to_le_bytes());
    (replaced(SOURCE, &entry, &bulk), feature.id.clone())
}

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the fixture")
}

/// The features charged with a failed computation, each a feature of the
/// document.
fn failed(result: &DecodeResult) -> Vec<String> {
    let code = F3dLossCode::FeatureComputationFailed.kind();
    let losses = result.report().losses.iter();
    let charged = losses
        .filter(|loss| loss.code == code)
        .map(|loss| loss.entity.clone().expect("the feature of the loss"))
        .collect::<Vec<_>>();
    let design = &result.ir().design;
    assert!(charged.iter().all(|id| {
        let mut features = design.features.iter();
        features.any(|feature| feature.id.as_str() == id)
    }));
    let mut evaluations = design.evaluations.iter();
    assert!(evaluations.all(|evaluation| evaluation.status == EvaluationStatus::Current));
    charged
}

#[test]
fn a_failed_feature_is_charged_once_alone_and_in_an_archive() {
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    for (word, expected) in [(0, 0), (2, 0), (3, 1)] {
        let (document, feature) = with_status(word);
        let alone = failed(&decode(&document));
        assert_eq!(alone.len(), expected, "word {word}");
        assert!(alone.iter().all(|charged| charged == feature.as_str()));
        let as_root = f3z_archive("root.f3d", &[("root.f3d", &document)]);
        assert_eq!(failed(&decode(&as_root)), alone);
        let as_member = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", &document)]);
        assert_eq!(failed(&decode(&as_member)).len(), expected);
    }
}
