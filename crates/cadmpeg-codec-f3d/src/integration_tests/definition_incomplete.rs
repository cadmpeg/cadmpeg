// SPDX-License-Identifier: Apache-2.0
//! The count of features without a complete definition, after the picks of
//! their operations resolve against the stored states.

use std::io::Cursor;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::f3z_archive;
use crate::F3dCodec;

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the fixture")
}

/// The `feature.definition-incomplete` message of `result`.
fn incomplete(result: &DecodeResult) -> Option<&str> {
    result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureDefinitionIncomplete.kind())
        .map(|loss| loss.message.as_str())
}

/// Whether an operand loss of `result` names `feature`.
fn operand_loss(result: &DecodeResult, feature: &Feature) -> bool {
    let codes = [
        F3dLossCode::FeatureDesignOperandNative.kind(),
        F3dLossCode::FeatureDesignOperandOmitted.kind(),
        F3dLossCode::FeatureNativeValueOmitted.kind(),
    ];
    result.report().losses.iter().any(|loss| {
        codes.contains(&loss.code)
            && loss
                .message
                .starts_with(&format!("feature {}:", feature.id.as_str()))
    })
}

#[test]
fn a_combine_whose_picks_resolve_is_not_counted_incomplete() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    let archive = f3z_archive("root.f3d", &[("root.f3d", document)]);
    for result in [decode(document), decode(&archive)] {
        let combine = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| matches!(feature.definition.operation, FeatureOperation::Combine(_)))
            .expect("a Combine feature");
        assert!(combine.unstated.is_none());
        assert!(!operand_loss(&result, combine));
        let FeatureOperation::Combine(operation) = &combine.definition.operation else {
            unreachable!();
        };
        for selection in [&operation.target, &operation.tools] {
            let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks else {
                panic!("named picks");
            };
            assert!(picks
                .as_slice()
                .iter()
                .all(|pick| !pick.resolved.is_empty()));
        }
        assert!(
            incomplete(&result).is_none_or(|message| !message.contains("Combine=")),
            "{:?}",
            incomplete(&result)
        );
    }
}
