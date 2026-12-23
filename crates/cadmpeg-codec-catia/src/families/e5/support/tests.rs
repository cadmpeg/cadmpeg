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
fn mode_one_facets_share_one_parameter() {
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
    assert_eq!(correspondence.program, E5ParameterProgram::Identity);
    let edge_support = E5EdgeSupport::Read(support);
    for pcurve in [1, 2] {
        assert_eq!(edge_support.corresponding_parameter(pcurve, 2.5), Some(2.5));
    }
}

#[test]
fn mode_two_shares_one_parameter_and_stores_a_second_reference_interval() {
    let mut tail = Vec::new();
    for value in [0.125_f64, 0.0, 3.0, 4.0, 5.0, 0.125] {
        tail.extend_from_slice(&value.to_le_bytes());
    }
    tail.extend_from_slice(&0_u32.to_le_bytes());
    let bytes = payload(2, &tail);
    assert_eq!(parse(0xc0, &bytes), parse(0xc0, &mode_one()));
    assert!(parse(0xc0, &bytes).is_some());
    assert!(parse(0xc1, &bytes).is_none());
    for length in 0..bytes.len() {
        assert!(parse(0xc0, &bytes[..length]).is_none(), "length {length}");
    }
}

#[test]
fn an_affine_map_and_the_two_intervals_are_independent() {
    let mut bytes = affine();
    // Upper co-facet limit 1e6: its image is far outside the reference limits.
    bytes[38..46].copy_from_slice(&1.0e6_f64.to_le_bytes());
    let support = E5EdgeSupport::Read(admit(&bytes).expect("affine map"));
    assert_eq!(support.corresponding_parameter(1, 3.0), Some(2.0));
    assert_eq!(
        support.map_accuracy().map(NonNegativeLength::get),
        Some(0.125)
    );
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
fn an_edge_support_with_two_co_facets_keeps_its_facets() {
    let mut program = vec![3, 0];
    for value in [2.0_f64, 8.0, 0.125, 0.0, 3.0, -2.0, 8.0] {
        program.extend_from_slice(&value.to_le_bytes());
    }
    for count in [&[0x82][..], &[2, 0, 0, 0]] {
        let mut bytes = vec![0x83, 0x81, 0x82, 0x83];
        bytes.extend_from_slice(count);
        bytes.extend_from_slice(&program);
        bytes.extend_from_slice(&program);
        for value in [2.0_f64, 8.0, 0.125] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        let support = parse_edge_support(0xc0, &bytes).expect("three facets");
        assert_eq!(support.pcurves(), [1, 2, 3]);
        assert_eq!(support.map_accuracy(), NonNegativeLength::new(0.125));
        assert_eq!(support.corresponding_parameter(1, 2.0), None);
        bytes[4] += 1;
        assert!(parse_edge_support(0xc0, &bytes).is_none());
    }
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

#[test]
fn support_references_admit_every_byte_mask_token() {
    let mut bytes = vec![0x81, 0x30, 0x01, 0x00, 0x81, 0x00, 0x00];
    for value in [0.0_f64, 1.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    let support = parse(0xc0, &bytes).expect("shifted support reference");
    let E5CurveSupportKind::Boundary { reference_curve } = support.kind else {
        panic!("boundary production");
    };
    assert_eq!(reference_curve, 0x0001 << 8);
    bytes[1..4].copy_from_slice(&[0x28, 0x34, 0x02]);
    let support = parse(0xc0, &bytes).expect("bytes 0 and 2 of the identity");
    assert_eq!(support.pcurves(), [0x02_0034]);
    let mut intersection = affine();
    intersection.splice(1..2, [0x30, 0x01, 0x00]);
    let support = parse(0xc1, &intersection).expect("shifted intersection reference");
    let E5CurveSupportKind::Intersection { curves, .. } = support.kind else {
        panic!("intersection production");
    };
    assert_eq!(curves, [0x0001 << 8, 2]);
}

#[test]
fn an_edge_support_keeps_its_facets_when_the_program_is_not_read() {
    let complete = affine();
    assert_eq!(
        parse_edge_support(0xc1, &complete),
        admit(&complete).map(E5EdgeSupport::Read)
    );
    let mut sampled = sampled();
    let last_co_site = sampled.len() - 4 - 24 - 8;
    sampled[last_co_site..last_co_site + 8].copy_from_slice(&3.0_f64.next_down().to_le_bytes());
    let mode_two = payload(2, &[0; 52]);
    for (class, bytes, accuracy) in [
        (0xc1, &sampled, 0.125),
        (0xc0, &mode_two, 0.0),
        (0xbf, &mode_two, 0.0),
    ] {
        assert!(parse(class, bytes).is_none());
        let support = parse_edge_support(class, bytes).expect("facet references");
        assert_eq!(support.map_accuracy(), NonNegativeLength::new(accuracy));
        assert_eq!(support.pcurves(), [1, 2]);
        assert!(support.is_intersection());
    }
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

#[test]
fn an_edge_support_without_a_two_facet_head_is_refused() {
    assert!(parse_edge_support(0xc0, &payload(4, &[0; 52])).is_none());
    let mut descending = payload(2, &[0; 52]);
    descending[6..14].copy_from_slice(&9.0_f64.to_le_bytes());
    assert!(parse_edge_support(0xc0, &descending).is_none());
    let mut boundary = vec![0x81, 0x81, 0x81, 0, 0];
    for value in [0.0_f64, 1.0, 0.5] {
        boundary.extend_from_slice(&value.to_le_bytes());
    }
    boundary.extend_from_slice(&0_u32.to_le_bytes());
    assert!(parse_edge_support(0xc0, &boundary).is_none());
}

#[test]
fn a_wide_sample_count_can_exceed_the_byte_form() {
    let sampled = |count: usize| {
        let last = f64::from(u32::try_from(count - 1).expect("small count"));
        let mut tail = Vec::new();
        for value in [0.125_f64, 0.0, last] {
            tail.extend_from_slice(&value.to_le_bytes());
        }
        tail.extend_from_slice(&u32::try_from(count).expect("small count").to_le_bytes());
        for index in 0..count {
            let site = f64::from(u32::try_from(index).expect("small count"));
            tail.extend_from_slice(&(2.0 + 6.0 * site / last).to_le_bytes());
        }
        for index in 0..count {
            tail.extend_from_slice(
                &f64::from(u32::try_from(index).expect("small count")).to_le_bytes(),
            );
        }
        for value in [2.0_f64, 8.0, 0.125] {
            tail.extend_from_slice(&value.to_le_bytes());
        }
        tail.extend_from_slice(&0_u32.to_le_bytes());
        payload(5, &tail)
    };
    for count in [127, 128, 300] {
        let bytes = sampled(count);
        assert!(admit(&bytes).is_some(), "count {count}");
        assert!(super::uses_wide_sample_count(0xc1, &bytes));
        assert!(admit(&bytes[..bytes.len() - 1]).is_none());
    }
}
