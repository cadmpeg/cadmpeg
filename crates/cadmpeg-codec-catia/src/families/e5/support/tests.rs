// SPDX-License-Identifier: Apache-2.0
//! Correspondence framing, arithmetic and resource admission.

use super::{parse, E5CurveSupport, E5CurveSupportKind, E5ParameterProgram};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::scalar::FiniteReal;

fn payload(mode: u8, tail: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x82, 0x81, 0x82, 0x81, mode, 0];
    for value in [2.0_f64, 8.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(tail);
    bytes
}

fn affine() -> Vec<u8> {
    let mut tail = Vec::new();
    for value in [0.125_f64, 0.0, 3.0, -2.0, 8.0, 2.0, 8.0, 0.125] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.extend_from_slice(&0_u32.to_le_bytes());
    payload(3, &tail)
}

fn sampled() -> Vec<u8> {
    let mut tail = Vec::new();
    for value in [0.125_f64, 0.0, 3.0] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.push(0x84);
    for value in [8.0_f64, 6.0, 3.0, 2.0, 0.0, 1.0, 2.0, 3.0, 2.0, 8.0, 0.125] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.extend_from_slice(&0_u32.to_le_bytes());
    payload(5, &tail)
}

fn admit(bytes: &[u8]) -> Option<E5CurveSupport> {
    parse(0xc1, bytes)
}

#[test]
fn affine_maps_retain_negative_scale_and_independent_fields() {
    let support = admit(&affine()).expect("negative affine map");
    let E5CurveSupportKind::Intersection {
        curves,
        correspondence,
    } = &support.kind
    else {
        panic!("intersection production");
    };
    assert_eq!(*curves, [1, 2]);
    assert_eq!(correspondence.map_accuracy.get(), 0.125);
    assert_eq!(correspondence.fit_tolerance.get(), 0.125);
    assert_eq!(correspondence.co_domain.map(FiniteReal::get), [0.0, 3.0]);
    assert!(
        matches!(correspondence.program, E5ParameterProgram::Affine { scale, offset }
        if scale.get() == -2.0 && offset.get() == 8.0)
    );
    let wire = json::to_value(&support).expect("store fields");
    assert_eq!(
        json::from_value::<E5CurveSupport>(wire.clone()).expect("load"),
        support
    );
    let mut conflicting = wire;
    conflicting["kind"]["correspondence"]["fit_tolerance"] = cadmpeg_core::json!(0.25);
    assert!(json::from_value::<E5CurveSupport>(conflicting).is_err());
}

#[test]
fn sampled_lanes_are_separate_and_need_no_affine_interpolation() {
    let support = admit(&sampled()).expect("non-affine sites");
    let E5CurveSupportKind::Intersection { correspondence, .. } = support.kind else {
        panic!("intersection production");
    };
    let E5ParameterProgram::Sampled {
        reference_parameters,
        co_parameters,
    } = correspondence.program
    else {
        panic!("sampled production");
    };
    assert_eq!(
        reference_parameters
            .iter()
            .map(|v| v.get())
            .collect::<Vec<_>>(),
        [8.0, 6.0, 3.0, 2.0]
    );
    assert_eq!(
        co_parameters.iter().map(|v| v.get()).collect::<Vec<_>>(),
        [0.0, 1.0, 2.0, 3.0]
    );
}

#[test]
fn incomplete_or_inconsistent_programs_are_rejected() {
    for bytes in [affine(), sampled()] {
        for length in 0..bytes.len() {
            assert!(admit(&bytes[..length]).is_none(), "length {length}");
        }
        let mut excess = bytes.clone();
        excess.push(0);
        assert!(admit(&excess).is_none());
        let mut terminal = bytes.clone();
        *terminal.last_mut().expect("terminal") = 1;
        assert!(admit(&terminal).is_none());
        let mut unknown = bytes;
        unknown[4] = 7;
        assert!(admit(&unknown).is_none());
    }
    let mut bytes = sampled();
    // Repeated reference site violates strict monotonicity.
    bytes[22 + 25 + 8..22 + 25 + 16].copy_from_slice(&8.0_f64.to_le_bytes());
    assert!(admit(&bytes).is_none());
    let mut bytes = affine();
    bytes[22 + 24..22 + 32].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(admit(&bytes).is_none());
}

fn mode_one() -> Vec<u8> {
    let mut tail = Vec::new();
    for value in [0.125_f64, 0.0, 3.0, 0.125] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.extend_from_slice(&0_u32.to_le_bytes());
    payload(1, &tail)
}

#[test]
fn mode_one_derives_the_increasing_map_onto_the_header_range() {
    let support = parse(0xc0, &mode_one()).expect("mode-1 support");
    let E5CurveSupportKind::Intersection {
        curves,
        correspondence,
    } = &support.kind
    else {
        panic!("intersection production");
    };
    assert_eq!(*curves, [1, 2]);
    assert_eq!(support.range.map(FiniteReal::get), [2.0, 8.0]);
    assert_eq!(correspondence.co_domain.map(FiniteReal::get), [0.0, 3.0]);
    assert_eq!(
        correspondence.active_reference_limits.map(FiniteReal::get),
        [2.0, 8.0]
    );
    assert!(
        matches!(correspondence.program, E5ParameterProgram::Affine { scale, offset }
        if scale.get() == 2.0 && offset.get() == 2.0)
    );
}

#[test]
fn class_bf_and_the_wide_header_use_the_c0_productions() {
    let bytes = affine();
    let short = parse(0xc0, &bytes).expect("class c0");
    assert_eq!(parse(0xbf, &bytes).expect("class bf"), short);
    let mut wide = Vec::new();
    wide.extend_from_slice(&bytes[..3]);
    wide.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, bytes[4], 0x00]);
    wide.extend_from_slice(&bytes[6..]);
    assert_eq!(parse(0xc0, &wide).expect("wide class c0"), short);
    assert_eq!(parse(0xbf, &wide).expect("wide class bf"), short);
    assert_eq!(
        parse(0xc1, &wide).expect("wide class c1"),
        parse(0xc1, &bytes).expect("class c1")
    );
    wide.push(0);
    assert!(parse(0xbf, &wide).is_none());
    assert!(parse(0xbf, &[0x81, 0x81, 0x81, 0, 0]).is_none());
}

#[test]
fn class_c0_mode_three_keeps_the_header_when_active_limits_differ() {
    let mut bytes = affine();
    bytes[62..70].copy_from_slice(&0.0_f64.to_le_bytes());
    bytes[70..78].copy_from_slice(&1.0_f64.to_le_bytes());
    assert!(admit(&bytes).is_none());
    let support = parse(0xc0, &bytes).expect("header range stays useful");
    let E5CurveSupportKind::Intersection { correspondence, .. } = &support.kind else {
        panic!("intersection production");
    };
    assert_eq!(
        correspondence.active_reference_limits.map(FiniteReal::get),
        [2.0, 8.0]
    );
}
