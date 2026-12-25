// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::container::InventorContainer;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, primary_envelope_fixture_with_design_version,
};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

/// A count binding record of `version`: the header without stamps, the marker,
/// the parameter reference, and the count reference.
fn count_binding(version: u8, parameter: u32, count: u32) -> Vec<u8> {
    let mut bytes = content_at(1, version, &[]);
    let qualified = |index: u32| index | 0x8000_0000;
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&qualified(parameter).to_le_bytes());
    bytes.extend_from_slice(&qualified(count).to_le_bytes());
    bytes
}

#[test]
fn count_binding_names_the_parameter_of_its_count() {
    for version in [19, 23, 25, 28, 31] {
        let bytes = count_binding(version, 411, 1305);
        let mut operands = Operands::default();
        with_bytes(&bytes, |ctx, source| {
            operands.read_count_binding(ctx, "generated", source, version)
        })
        .expect("valid synthetic count binding");
        assert_eq!(
            operands.count_parameter("generated", 1304),
            Some(reference(411)),
            "version {version}"
        );
    }
}

#[test]
fn count_binding_needs_its_marker_its_two_references_and_no_more() {
    let bytes = count_binding(29, 411, 1305);
    for end in 0..bytes.len() {
        let mut operands = Operands::default();
        assert!(
            with_bytes(&bytes[..end], |ctx, source| {
                operands.read_count_binding(ctx, "generated", source, 29)
            })
            .is_err(),
            "truncation to {end} bytes"
        );
    }
    let mut operands = Operands::default();
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(with_bytes(&extra, |ctx, source| {
        operands.read_count_binding(ctx, "generated", source, 29)
    })
    .is_err());

    let mut wrong_marker = bytes;
    wrong_marker[26..30].copy_from_slice(&0u32.to_le_bytes());
    assert!(with_bytes(&wrong_marker, |ctx, source| {
        operands.read_count_binding(ctx, "generated", source, 29)
    })
    .is_err());
}

#[test]
fn count_binding_without_a_count_record_binds_nothing() {
    for (parameter, count) in [(411, 0), (0, 1305), (0, 0)] {
        let bytes = count_binding(25, parameter, count);
        let mut operands = Operands::default();
        with_bytes(&bytes, |ctx, source| {
            operands.read_count_binding(ctx, "generated", source, 25)
        })
        .expect("unbound count binding");
        assert_eq!(operands.count_parameter("generated", 1304), None);
    }
}

#[test]
fn count_binding_admits_a_repeated_count_once() {
    let first = count_binding(25, 411, 1305);
    let second = count_binding(25, 415, 1305);
    let mut operands = Operands::default();
    for bytes in [&first, &second] {
        with_bytes(bytes, |ctx, source| {
            operands.read_count_binding(ctx, "generated", source, 25)
        })
        .expect("count binding");
    }
    assert_eq!(operands.count_parameter("generated", 1304), None);
}

#[test]
fn a_segment_with_either_pattern_family_reads_its_count_bindings() {
    for (family, read) in [
        (crate::feature::CIRCULAR_PATTERN_FEATURE_TYPE, true),
        (crate::feature::RECTANGULAR_PATTERN_FEATURE_TYPE, true),
        (crate::feature::FEATURE_TYPE, false),
    ] {
        let bytes = primary_envelope_fixture_with_design_version(
            &acis_sphere_kernel_stream(21_800),
            &[
                (family, Vec::new()),
                (COUNT_BINDING_TYPE, count_binding(18, 411, 1305)),
            ],
            18,
        );
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let container = InventorContainer::open(&ctx, source).expect("framed envelope");
        let inventory =
            crate::test_support::features(&ctx, &container.rse).expect("feature inventory");
        assert_eq!(!inventory.pattern_operands.count_bindings.is_empty(), read);
    }
}

/// The count property ordinal of the fixture pattern's first direction, and the
/// parameter record that ordinal 70 holds.
const FIXTURE_COUNT: u32 = 86;

fn bound_index(
    value: ParameterValue,
) -> (crate::design::PmDcParameter, crate::design::ReadParameter) {
    let raw = raw_parameter(70);
    let neutral = neutral_parameter(&raw, value);
    (raw, neutral)
}

#[test]
fn a_bound_count_resolves_to_its_parameter() {
    let (raw, neutral) = bound_index(ParameterValue::Real(
        cadmpeg_ir::scalar::FiniteReal::new(3.0).expect("value"),
    ));
    let records = [raw.clone()];
    let reads = [neutral];
    let index = test_projection_index(&[], &records, &reads, &[], &[], &[], &[], &[]);
    let mut operands = Operands::default();
    operands
        .count_bindings
        .insert(("generated".into(), FIXTURE_COUNT), Some(reference(71)));
    let source = pattern(21, false);
    assert_eq!(
        count_parameter(&source, FIXTURE_COUNT, 3, &index, &operands),
        Some(cadmpeg_ir::design::ids::ParameterId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "design", "parameter"),
            raw.identity.key().expect("identity key"),
        ))
    );
    assert!(count_parameter(&source, FIXTURE_COUNT, 4, &index, &operands).is_none());
}

#[test]
fn a_count_bound_to_a_length_parameter_stays_a_literal() {
    let (raw, neutral) = bound_index(ParameterValue::Length(
        Length::new(3.0).expect("valid synthetic pattern fixture"),
    ));
    let records = [raw];
    let reads = [neutral];
    let index = test_projection_index(&[], &records, &reads, &[], &[], &[], &[], &[]);
    let mut operands = Operands::default();
    operands
        .count_bindings
        .insert(("generated".into(), FIXTURE_COUNT), Some(reference(71)));
    let source = pattern(21, false);
    assert!(count_parameter(&source, FIXTURE_COUNT, 3, &index, &operands).is_none());
}
