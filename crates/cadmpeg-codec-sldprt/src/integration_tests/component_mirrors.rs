// SPDX-License-Identifier: Apache-2.0
//! Component mirror features of a decoded assembly.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::assembly::{MirrorOrientation, MirrorReversal};
use cadmpeg_ir::topology::Unstated;

use crate::loss::SldprtLossCode;
use crate::test_support::mirror::{assembly, configuration, resolved_features, tree, x_plane};
use crate::SldprtCodec;

/// The copy of the seed across the plane x = 0, reversed along the seed's Z
/// axis through the seed-frame point (20, 12.5, 12.5).
const COPY_Z: &str = "-1 0 0 0 0 1 0 0 0 0 -1 0 -0.06 0.03 0.04 1";

fn decode(tree: &str, code: u16, stamps: &[u32]) -> DecodeResult {
    let source = assembly(
        tree,
        &resolved_features(25, x_plane(0.0), code, stamps),
        &configuration(26, 25, 25),
    );
    SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode")
}

fn untyped_messages(decoded: &DecodeResult) -> Vec<String> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::AssemblyMirrorNotTyped.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

fn assert_valid(decoded: &DecodeResult) {
    let report = cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate");
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn a_copied_component_states_its_seed_plane_result_and_orientation() {
    let decoded = decode(&tree("8", COPY_Z), 0, &[578]);
    assert_valid(&decoded);
    assert!(untyped_messages(&decoded).is_empty());
    let [feature] = decoded.ir().design.features.as_slice() else {
        panic!("one feature: {:?}", decoded.ir().design.features);
    };
    assert_eq!(feature.name.as_deref(), Some("MirrorComponent1"));
    assert_eq!(feature.unstated, Some(Unstated::Members));
    let FeatureOperation::MirrorComponents(mirror) = &feature.definition.operation else {
        panic!("a typed mirror: {:?}", feature.definition.operation);
    };
    let [result] = mirror.results.as_slice() else {
        panic!("one result: {:?}", mirror.results);
    };
    assert_eq!(result.occurrence.as_str(), "sldprt:assembly:occurrence#7");
    assert_eq!(
        result.orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::Z,
            about: None,
        })
    );
    let [scope] = decoded.ir().design.scopes.as_slice() else {
        panic!("one scope");
    };
    assert_eq!(scope.roots.len(), 1);
}

#[test]
fn a_result_of_another_component_model_is_an_opposite_hand_result() {
    let decoded = decode(&tree("9", COPY_Z), 0, &[578]);
    assert_valid(&decoded);
    assert!(untyped_messages(&decoded).is_empty());
    let [feature] = decoded.ir().design.features.as_slice() else {
        panic!("one feature: {:?}", decoded.ir().design.features);
    };
    assert_eq!(feature.unstated, None);
    let FeatureOperation::MirrorComponents(mirror) = &feature.definition.operation else {
        panic!("a typed mirror: {:?}", feature.definition.operation);
    };
    let [result] = mirror.results.as_slice() else {
        panic!("one result: {:?}", mirror.results);
    };
    assert_eq!(result.occurrence.as_str(), "sldprt:assembly:occurrence#7");
    assert_eq!(result.orientation, None);
}

/// The one feature of a valid decode.
#[track_caller]
fn sole_feature(decoded: &DecodeResult) -> &cadmpeg_ir::design::feature::Feature {
    assert_valid(decoded);
    let [feature] = decoded.ir().design.features.as_slice() else {
        panic!("one feature: {:?}", decoded.ir().design.features);
    };
    feature
}

fn assert_unresolved(decoded: &DecodeResult, why: &str) {
    let feature = sole_feature(decoded);
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::unresolved(OperationFamily::MirrorComponents)
    );
    assert_eq!(feature.unstated, None);
    assert_untyped_loss(decoded, why);
}

fn assert_unjoined(decoded: &DecodeResult, why: &str) {
    let feature = sole_feature(decoded);
    let FeatureOperation::Native { kind, .. } = &feature.definition.operation else {
        panic!("a native operation: {:?}", feature.definition.operation);
    };
    assert_eq!(kind.as_str(), "sldprt:MirrorComponent");
    assert_eq!(feature.unstated, None);
    assert_untyped_loss(decoded, why);
}

fn assert_untyped_loss(decoded: &DecodeResult, why: &str) {
    let messages = untyped_messages(decoded);
    let [message] = messages.as_slice() else {
        panic!("one loss: {messages:?}");
    };
    assert!(message.contains(why), "{message}");
}

#[test]
fn placements_that_disagree_with_the_orientation_state_no_operands() {
    assert_unresolved(&decode(&tree("8", COPY_Z), 1, &[578]), "do not agree");
}

#[test]
fn two_seeds_or_an_unplaced_seed_are_a_native_operation() {
    assert_unjoined(
        &decode(&tree("8", COPY_Z), 0, &[578, 104]),
        "exactly one seed",
    );
    assert_unjoined(&decode(&tree("8", COPY_Z), 0, &[999]), "seed stamp");
}

#[test]
fn a_geometry_decode_states_no_component_mirror() {
    let source = assembly(
        &tree("8", COPY_Z),
        &resolved_features(25, x_plane(0.0), 0, &[578]),
        &configuration(26, 25, 25),
    );
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
        ..DecodeOptions::default()
    };
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &options)
        .expect("decode");
    assert_valid(&decoded);
    assert!(decoded.ir().design.features.is_empty());
    assert!(decoded.ir().design.containers.is_empty());
    assert!(decoded.ir().design.scopes.is_empty());
    assert!(!decoded.ir().model.occurrences.is_empty());
    assert!(untyped_messages(&decoded).is_empty());
}
