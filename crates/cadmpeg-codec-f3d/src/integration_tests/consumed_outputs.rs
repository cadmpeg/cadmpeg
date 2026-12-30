// SPDX-License-Identifier: Apache-2.0
//! The bodies that a feature of a Fusion document makes and that a later
//! timeline item consumes.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDemand, Product};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

const JOIN: &[u8] = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
const REPEATED: &[u8] = include_bytes!("../../../../corpus/f3d/combine_pattern_seed_repeated.f3d");

/// An archive whose linked document holds several BREP blobs.
const LINKED: &[u8] = include_bytes!("../../../../corpus/f3d/hidden_part_in_linked_design.f3z");

/// The messages of `result` that report an unbound output.
fn unbound(result: &DecodeResult) -> Vec<&str> {
    let code = F3dLossCode::FeatureOutputBodyUnbound.kind();
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

fn read(bytes: &[u8], demand: DecodeDemand) -> DecodeResult {
    let options = DecodeOptions {
        demand,
        ..DecodeOptions::default()
    };
    F3dCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode the fixture")
}

fn decode(bytes: &[u8]) -> DecodeResult {
    read(bytes, DecodeDemand::everything())
}

fn without_states(bytes: &[u8]) -> DecodeResult {
    let demand = DecodeDemand::everything();
    read(bytes, demand.without(Product::StoredStates))
}

/// The number of unbound outputs that the scopes of `result` keep.
fn kept(result: &DecodeResult) -> usize {
    f3d_native(result.ir())
        .design_parameter_scopes
        .iter()
        .map(|scope| scope.unbound_outputs.len())
        .sum()
}

/// The Combine consumes the body of the second Extrude, which the state after
/// that Extrude holds.
#[test]
fn a_consumed_tool_body_that_the_stored_state_holds_is_not_reported() {
    let result = decode(JOIN);
    assert_eq!(kept(&result), 1);
    assert_eq!(unbound(&result), [""; 0]);
    let stateless = without_states(JOIN);
    let [message] = unbound(&stateless)[..] else {
        panic!("one report without the stored states");
    };
    assert!(message.contains(":Extrude2:"), "{message}");
}

/// The state after the Combine does not hold the tool body that the Combine
/// consumes.
#[test]
fn a_slot_that_the_state_after_its_feature_lacks_is_reported() {
    let result = decode(REPEATED);
    let [message] = unbound(&result)[..] else {
        panic!("one report: {:?}", unbound(&result));
    };
    assert!(message.contains(":Combine1:"), "{message}");
    assert_eq!(unbound(&without_states(REPEATED)).len(), 3);
}

#[test]
fn an_archive_member_reports_the_outputs_that_its_document_reports_alone() {
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    for (document, alone, stateless) in [(JOIN, 0, 1), (REPEATED, 1, 3)] {
        let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", document)]);
        assert_eq!(unbound(&decode(&archive)).len(), alone);
        assert_eq!(unbound(&without_states(&archive)).len(), stateless);
    }
}

#[test]
fn a_consumed_body_of_one_of_several_blobs_is_not_reported() {
    let result = decode(LINKED);
    assert_eq!(kept(&result), 3);
    assert_eq!(unbound(&result), [""; 0]);
    assert_eq!(unbound(&without_states(LINKED)).len(), 3);
}
