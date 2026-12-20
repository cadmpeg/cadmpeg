// SPDX-License-Identifier: Apache-2.0
//! The count of features without a complete definition, after the picks of
//! their operations resolve against the stored states.

use std::io::Cursor;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::selection::{MemberOrder, Picks, Selection};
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

/// Whether every pick of `selection` resolves to at least one entity.
fn resolved<O: MemberOrder>(selection: &Selection<O>) -> bool {
    let Picks::Named(picks) = &selection.picks else {
        return false;
    };
    picks.as_slice().iter().all(|pick| {
        pick.resolved
            .as_ref()
            .is_some_and(|entities| !entities.is_empty())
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
            panic!("unexpected branch");
        };
        let target = operation.target.as_ref().expect("a target");
        assert!(resolved(target));
        assert!(resolved(&operation.tools));
        assert!(
            incomplete(&result).is_none_or(|message| !message.contains("Combine=")),
            "{:?}",
            incomplete(&result)
        );
    }
}

/// The number of features of `result` that carry a reason to be incomplete:
/// an `unstated` mark, a native or unresolved operation, or an operand loss.
fn features_with_a_gap(result: &DecodeResult) -> usize {
    result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            feature.unstated.is_some()
                || matches!(
                    feature.definition.operation,
                    FeatureOperation::Native { .. } | FeatureOperation::Unresolved { .. }
                )
                || operand_loss(result, feature)
        })
        .count()
}

#[test]
fn an_archive_counts_only_the_features_that_keep_a_gap_after_its_members_resolve() {
    let archive = include_bytes!("../../../../corpus/f3d/component_insert_moved_by_joint.f3z");
    let result = decode(archive);
    let counted = incomplete(&result)
        .and_then(|message| message.split(' ').next())
        .map_or(0, |count| count.parse::<usize>().expect("a leading count"));
    assert_eq!(
        counted,
        features_with_a_gap(&result),
        "{:?}",
        incomplete(&result)
    );
}
