// SPDX-License-Identifier: Apache-2.0
//! The status of the state after a feature whose status record states an error.

use std::io::Cursor;

use cadmpeg_core::decode::{index_from_u64, View};
use cadmpeg_f3d_native::bytes::{local_reference_target, PLAIN_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::ids::{native_stream, stream_entry_name};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use super::configuration_wire::{replaced, written_with_losses};
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::native_fixture::{decode_full, f3d_native};
use crate::test_support::zip_fixture::with_scan;
use crate::F3dCodec;

const SOURCE: &[u8] = include_bytes!("../../../../corpus/f3d/combine_tools_n3.f3d");
/// The place of the status word in a record without references.
const STATUS_WORD: usize = 29;

/// [`SOURCE`] with `word` in the status record of one feature, and the number
/// of that feature among the evaluated states.
fn with_status(word: u32) -> (Vec<u8>, usize) {
    let decoded = decode_full(SOURCE);
    let design = &decoded.ir().design;
    let position = 1;
    let feature = design.evaluations[position]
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
    (replaced(SOURCE, &entry, &bulk), position)
}

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the fixture")
}

fn failed(result: &DecodeResult) -> Vec<FeatureId> {
    let evaluations = result.ir().design.evaluations.iter();
    evaluations
        .filter(|evaluation| evaluation.status == EvaluationStatus::Failed)
        .filter_map(|evaluation| evaluation.of.feature().cloned())
        .collect()
}

#[test]
fn an_error_of_a_feature_marks_the_state_after_it_alone_and_in_an_archive() {
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    for (word, expected) in [(0, 0), (2, 0), (3, 1)] {
        let (document, position) = with_status(word);
        let alone = decode(&document);
        let marked = failed(&alone);
        assert_eq!(marked.len(), expected, "word {word}");
        let evaluated = alone.ir().design.evaluations[position].of.feature();
        assert!(marked.iter().all(|feature| Some(feature) == evaluated));
        let as_root = f3z_archive("root.f3d", &[("root.f3d", &document)]);
        assert_eq!(failed(&decode(&as_root)), marked);
        let as_member = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", &document)]);
        assert_eq!(failed(&decode(&as_member)).len(), expected);
    }
}

#[test]
fn a_patched_archive_keeps_the_error_of_its_source() {
    let (document, _) = with_status(3);
    let decoded = decode(&document);
    let mut edited = decoded.ir().clone();
    let mut scopes = edited.design.scopes.iter_mut();
    let scope = scopes
        .find(|scope| !scope.current.is_empty())
        .expect("a current state");
    scope.current[0].status = EvaluationStatus::Stale;
    let (_, losses) = written_with_losses(&edited, decoded.source_fidelity());
    let named = |status: &str| {
        losses.iter().any(|loss| {
            loss.code.to_string() == "export/evaluation.stale" && loss.message.contains(status)
        })
    };
    assert!(named("(stale)"));
    assert!(!named("(failed)"));
}
