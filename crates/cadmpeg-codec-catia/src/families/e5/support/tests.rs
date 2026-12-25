// SPDX-License-Identifier: Apache-2.0
//! Correspondence framing, arithmetic and resource admission.

use super::{
    parse, parse_edge_support, E5CurveSupport, E5CurveSupportKind, E5EdgeSupport,
    E5ParameterProgram,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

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

fn wide_sampled() -> Vec<u8> {
    let mut tail = Vec::new();
    for value in [0.125_f64, 0.0, 3.0] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.extend_from_slice(&4_u32.to_le_bytes());
    for value in [8.0_f64, 6.0, 3.0, 2.0, 0.0, 1.0, 2.0, 3.0, 2.0, 8.0, 0.125] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.extend_from_slice(&0_u32.to_le_bytes());
    payload(5, &tail)
}

#[test]
fn wide_sample_count_reads_the_same_lanes_as_the_compact_count() {
    let compact = admit(&sampled()).expect("compact count");
    let wide = admit(&wide_sampled()).expect("u32le count");
    assert_eq!(wide, compact);
    assert!(super::uses_wide_sample_count(0xc1, &wide_sampled()));
    assert!(!super::uses_wide_sample_count(0xc1, &sampled()));
    let mut drifted = wide_sampled();
    let co_site = 6 + 16 + 24 + 4 + 32;
    drifted[co_site..co_site + 8].copy_from_slice(&1.0e-15_f64.to_le_bytes());
    assert!(admit(&drifted).is_none());
}

#[test]
fn a_correspondence_maps_a_parameter_to_the_other_facet() {
    let support = E5EdgeSupport::Read(admit(&affine()).expect("affine map"));
    assert_eq!(support.other_facet(1), Some(2));
    assert_eq!(support.other_facet(2), Some(1));
    assert_eq!(support.other_facet(3), None);
    // reference = -2 * co + 8
    assert_eq!(support.corresponding_parameter(1, 3.0), Some(2.0));
    assert_eq!(support.corresponding_parameter(2, 2.0), Some(3.0));

    let support = E5EdgeSupport::Read(admit(&sampled()).expect("sampled map"));
    assert_eq!(support.corresponding_parameter(1, 1.0), Some(6.0));
    assert_eq!(support.corresponding_parameter(2, 6.0), Some(1.0));
    assert_eq!(support.corresponding_parameter(1, 1.5), None);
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

#[test]
fn an_unread_program_confirms_the_accuracy_that_its_fit_tolerance_repeats() {
    let mut bytes = sampled();
    let end = bytes.len();
    let last_co_site = end - 4 - 24 - 8;
    bytes[last_co_site..last_co_site + 8].copy_from_slice(&3.0_f64.next_down().to_le_bytes());
    assert!(parse(0xc1, &bytes).is_none());
    let confirmed = |bytes: &[u8]| {
        parse_edge_support(0xc1, bytes)
            .expect("facet references")
            .confirmed_accuracy()
    };
    assert_eq!(confirmed(&bytes), NonNegativeLength::new(0.125));
    bytes[end - 12..end - 4].copy_from_slice(&0.125_f64.next_up().to_le_bytes());
    assert_eq!(confirmed(&bytes), None);
}
