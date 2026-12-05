// SPDX-License-Identifier: Apache-2.0
//! The stored states of the root document of a `.f3z` archive.

use std::io::Cursor;

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::f3z_archive;
use crate::F3dCodec;

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the fixture")
}

/// The Combine assumption losses of `result`.
fn combine_assumptions(result: &DecodeResult) -> Vec<&LossNote> {
    let codes = [
        F3dLossCode::FeatureCombineKeptToolsJoinAssumed.kind(),
        F3dLossCode::FeatureCombineKeptToolsCutAssumed.kind(),
    ];
    result
        .report()
        .losses
        .iter()
        .filter(|loss| codes.contains(&loss.code))
        .collect()
}

#[test]
fn an_archive_root_states_the_evaluations_that_its_document_states_alone() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    let alone = decode(document);
    let archived = decode(&f3z_archive("root.f3d", &[("root.f3d", document)]));
    let evaluations = &alone.ir().design.evaluations;
    assert!(!evaluations.is_empty());
    assert_eq!(&archived.ir().design.evaluations, evaluations);
    assert_eq!(archived.ir().design.features, alone.ir().design.features);
    assert_eq!(combine_assumptions(&archived), combine_assumptions(&alone));
    let unread = archived
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "history.states-unread")
        .collect::<Vec<_>>();
    assert!(unread.is_empty(), "{unread:#?}");
}

