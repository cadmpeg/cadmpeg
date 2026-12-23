// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose component-creating items are suppressed or rolled
//! back.

use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::Occurrence;

use crate::loss::F3dLossCode;

/// The one occurrence whose carrier stores the occurrence GUID `guid`.
fn occurrence<'a>(ir: &'a CadIr, guid: &str) -> &'a Occurrence {
    let mut named = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.id.as_str().ends_with(guid));
    let occurrence = named.next().expect("a placed occurrence");
    assert!(named.next().is_none());
    occurrence
}

/// Checks the suppression of the occurrence of each GUID and the number of
/// current bodies.
fn check(bytes: &'static [u8], expected: &[(&str, Option<bool>)], bodies: usize) {
    let result = super::corpus_decode(bytes);
    let ir = result.ir();
    for (guid, suppressed) in expected {
        assert_eq!(occurrence(ir, guid).suppressed, *suppressed, "{guid}");
    }
    assert_eq!(ir.geometry.bodies.len(), bodies);
    let assumed = F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != assumed));
}

#[test]
fn a_suppressed_component_step_takes_its_occurrence_and_the_nested_one_out() {
    check(
        include_bytes!("../../../../corpus/f3d/component_step_suppressed_nested.f3d"),
        &[
            ("59b3ab46-0088-4e19-b78c-d7382436ee83", None),
            ("29393721-16d6-4f24-a8d1-f2ce44e28421", Some(true)),
            ("bd45173d-5815-43a2-929e-1b96e12aa05e", Some(true)),
        ],
        1,
    );
}

#[test]
fn a_suppressed_component_mirror_takes_its_copies_out() {
    check(
        include_bytes!("../../../../corpus/f3d/component_mirror_suppressed.f3d"),
        &[
            ("d3f41e23-f87b-48f8-9e0c-f53b0fa6d75a", None),
            ("1d77fd92-3cf0-4efc-9cc9-1b2922efa041", None),
            ("ef4a5236-7795-4262-aa85-1422542c038b", Some(true)),
            ("b2117e08-a664-45a7-972f-ef96a0d098f3", Some(true)),
        ],
        2,
    );
}

/// A geometry decode leaves the same occurrences out of the product.
#[test]
fn a_geometry_decode_states_the_same_suppression() {
    let inputs = [
        (
            "component_step_suppressed_nested",
            include_bytes!("../../../../corpus/f3d/component_step_suppressed_nested.f3d").to_vec(),
        ),
        (
            "component_mirror_suppressed",
            include_bytes!("../../../../corpus/f3d/component_mirror_suppressed.f3d").to_vec(),
        ),
        (
            "component_step_rolled_back",
            include_bytes!("../../../../corpus/f3d/component_step_rolled_back.f3d").to_vec(),
        ),
    ];
    let summary =
        cadmpeg_test_support::depth::assert_geometry_agrees_with_full(&crate::F3dCodec, &inputs);
    assert_eq!(summary.cut, inputs.len(), "{summary:?}");
}

/// The occurrence exists from its creating item on, and the marker stands
/// before that item.
#[test]
fn a_rolled_back_component_step_keeps_its_occurrence_after_the_marker() {
    const BYTES: &[u8] = include_bytes!("../../../../corpus/f3d/component_step_rolled_back.f3d");
    const ROLLED: &str = "0c221ed6-08ed-4da4-bda4-0b779f91cc7d";
    check(
        BYTES,
        &[
            ("bfbd1c12-499a-4536-a6fb-4d219a0b30ec", None),
            (ROLLED, None),
        ],
        1,
    );
    let result = super::corpus_decode(BYTES);
    let ir = result.ir();
    let [Container::Ordered {
        rollback: Some(Rollback::Before(Member::Feature(next))),
        ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one timeline with a marker before a feature")
    };
    let step = ir
        .design
        .features
        .iter()
        .find(|feature| &feature.id == next)
        .expect("the item after the marker");
    let FeatureOperation::Place(place) = &step.definition.operation else {
        panic!("a component step")
    };
    assert_eq!(place.occurrence, occurrence(ir, ROLLED).id);
}
