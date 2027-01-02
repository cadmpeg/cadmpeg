// SPDX-License-Identifier: Apache-2.0
//! Record-decoder tests for the `b2` family over synthetic byte fixtures.

#![allow(clippy::doc_markdown)]

mod parameter_points;

use crate::test_support::test_b2::{
    b2_adjacent_face_owner_stream, b2_adjacent_secondary_face_owner_stream, b2_circle_stream,
    b2_class60_reference_stream, b2_cone_stream, b2_cylinder_stream, b2_edge_parameter_stream_for,
    b2_face_node_5f_stream, b2_line_profile_stream, b2_owner_chart_stream,
    b2_owner_chart_stream_with_extended_bridge, b2_owner_packet_stream,
    b2_range_origin_cylinder_stream, b2_resolved_revolution_stream, b2_revolution_stream,
    b2_sphere_stream, b2_torus_stream, b2_width_coded_owner_with_allocation_stream,
};

#[test]
fn b2_owner_packet_parser_rejects_invalid_numeric_tail_framing() {
    let valid = b2_owner_packet_stream();
    let tail = valid.len() - 62;
    for (offset, replacement) in [
        (0, vec![0x85]),
        (1, vec![0x40]),
        (4, vec![0x0c]),
        (37, vec![0x00]),
        (5, f64::NAN.to_le_bytes().to_vec()),
        (5, 13.0f64.to_le_bytes().to_vec()),
        (38, f32::INFINITY.to_le_bytes().to_vec()),
        (38, 2.0f32.to_le_bytes().to_vec()),
    ] {
        let mut invalid = valid.clone();
        invalid[tail + offset..tail + offset + replacement.len()].copy_from_slice(&replacement);
        assert!(crate::families::b2::records::b2_owner_packets(&invalid).is_empty());
    }
}

#[test]
fn fixed_owner_backward_identities_resolve_in_the_local_allocation_sequence() {
    let (mut bytes, target_positions, owner_pos) = b2_width_coded_owner_with_allocation_stream();
    let records = crate::wire::records::consolidated_records(&bytes);
    let targets = super::b2_owner_identity_targets_from_records(&bytes, &records);

    assert_eq!(
        targets
            .iter()
            .map(|target| (
                target.owner_pos,
                target.slot,
                target.distance,
                target.target_pos,
                u8::from(target.target_class),
            ))
            .collect::<Vec<_>>(),
        [
            (owner_pos, 0, 1, target_positions[4], 0x5e),
            (owner_pos, 2, 4, target_positions[1], 0x5e),
            (owner_pos, 4, 2, target_positions[3], 0x5e),
            (owner_pos, 6, 3, target_positions[2], 0x5d),
            (owner_pos, 8, 5, target_positions[0], 0x5d),
        ]
    );

    let records = crate::wire::records::consolidated_records_in_range_sources(
        &bytes,
        [
            std::iter::once(0..owner_pos),
            std::iter::once(owner_pos..bytes.len()),
        ],
    );
    let packets = crate::families::b2::records::b2_owner_packets_from_records(&bytes, &records)
        .collect::<Vec<_>>();
    let [packet] = packets.as_slice() else {
        panic!("one source-scoped owner packet")
    };
    assert_eq!(packet.source_index, 1);
    assert!(super::b2_owner_identity_targets_from_records(&bytes, &records).is_empty());

    bytes.insert(owner_pos, 0x00);
    let records = crate::wire::records::consolidated_records(&bytes);
    assert!(super::b2_owner_identity_targets_from_records(&bytes, &records).is_empty());
}

#[test]
fn fixed_owner_backward_identities_count_allocation_addresses() {
    let (mut bytes, target_positions, owner_pos) = b2_width_coded_owner_with_allocation_stream();
    // A record of another class takes an address between the targets and the owner.
    let side = crate::test_support::test_b2::b2_frame_advancing(0x18, 1, &[0]);
    let owner_pos_after = owner_pos + side.len();
    bytes.splice(owner_pos..owner_pos, side);
    let records = crate::wire::records::consolidated_records(&bytes);

    let targets = super::b2_owner_identity_targets_from_records(&bytes, &records);

    assert_eq!(
        targets
            .iter()
            .map(|target| (target.owner_pos, target.slot, target.target_pos))
            .collect::<Vec<_>>(),
        [
            (owner_pos_after, 2, target_positions[2]),
            (owner_pos_after, 4, target_positions[4]),
            (owner_pos_after, 6, target_positions[3]),
            (owner_pos_after, 8, target_positions[1]),
        ]
    );
}

#[test]
fn fixed_owner_backward_identities_do_not_cross_group_separator() {
    let (mut bytes, _target_positions, owner_pos) = b2_width_coded_owner_with_allocation_stream();
    bytes.splice(owner_pos..owner_pos, b2_class60_reference_stream());
    let records = crate::wire::records::consolidated_records(&bytes);

    assert!(super::b2_owner_identity_targets_from_records(&bytes, &records).is_empty());
}

#[test]
fn fixed_owner_boundary_requires_one_simple_four_edge_cycle() {
    use std::collections::HashMap;

    use crate::families::b2::records::{b2_closed_owner_boundary_edges, B2OwnerIdentityTarget};

    let targets = [(5, 13), (1, 10), (7, 16), (3, 14)]
        .into_iter()
        .map(|(slot, target_pos)| B2OwnerIdentityTarget {
            owner_pos: 20,
            source_index: 0,
            slot,
            distance: 1,
            target_pos,
            target_class: crate::families::b2::records::CatiaOwnerIdentityClass::Edge,
        })
        .collect::<Vec<_>>();
    let endpoints = HashMap::from([
        (10, [100, 101]),
        (13, [102, 103]),
        (14, [100, 102]),
        (16, [101, 103]),
    ]);

    let edges = b2_closed_owner_boundary_edges(&targets, &endpoints)
        .expect("four class-5e targets close a cycle");
    assert_eq!(edges.map(|edge| edge.slot), [1, 3, 5, 7]);
    assert_eq!(edges[0].endpoint_records, [100, 101]);

    let mut open = endpoints.clone();
    open.insert(16, [101, 104]);
    assert!(b2_closed_owner_boundary_edges(&targets, &open).is_none());

    let mut mixed_classes = targets.clone();
    mixed_classes[0].target_class = crate::families::b2::records::CatiaOwnerIdentityClass::Vertex;
    assert!(b2_closed_owner_boundary_edges(&mixed_classes, &endpoints).is_none());

    let mut duplicate = endpoints;
    duplicate.insert(16, [100, 101]);
    assert!(b2_closed_owner_boundary_edges(&targets, &duplicate).is_none());
}

#[test]
fn owner_chart_rejects_owned_child_in_place_of_preceding_carrier() {
    let mut bytes = b2_owner_chart_stream_with_extended_bridge();
    let records = crate::wire::records::consolidated_records(&bytes);
    let carrier_reference = records
        .iter()
        .find(|record| record.class() == 0x37)
        .and_then(crate::wire::records::ConsolidatedRecord::payload)
        .expect("complete extended bridge")
        .start
        + 1;
    assert_eq!(bytes[carrier_reference], 0x05);
    bytes[carrier_reference] = 0x07;
    let records = crate::wire::records::consolidated_records(&bytes);
    assert!(super::b2_owner_charts_from_records(&bytes, &records).is_empty());
    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(native.consolidated_owner_packets.len(), 1);
    assert!(native.consolidated_owner_packets[0].owner_chart().is_none());
}

#[test]
fn owner_chart_rejects_selector_order_bound_mismatch_and_unframed_gap() {
    let valid = b2_owner_chart_stream(0x2b);
    let records = crate::wire::records::consolidated_records(&valid);
    let side_05 = records
        .iter()
        .find(|record| record.class() == 0x18)
        .expect("first owner-chart side");

    let mut wrong_selector = valid.clone();
    wrong_selector[side_05.payload().unwrap().start] = 0x09;
    let records = crate::wire::records::consolidated_records(&wrong_selector);
    assert!(super::b2_owner_charts_from_records(&wrong_selector, &records).is_empty());

    let mut wrong_bound = valid.clone();
    wrong_bound[side_05.payload().unwrap().start + 2..side_05.payload().unwrap().start + 10]
        .copy_from_slice(&8.0f64.to_le_bytes());
    let records = crate::wire::records::consolidated_records(&wrong_bound);
    assert!(super::b2_owner_charts_from_records(&wrong_bound, &records).is_empty());

    let mut separated = valid;
    separated.insert(side_05.byte_offset(), 0x00);
    let records = crate::wire::records::consolidated_records(&separated);
    assert!(super::b2_owner_charts_from_records(&separated, &records).is_empty());
}

#[test]
fn b2_adjacent_face_owner_requires_adjacency_and_successor_identity() {
    let pairs =
        crate::families::b2::records::b2_adjacent_face_owners(&b2_adjacent_face_owner_stream());
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].face_node.target, 1003);
    assert_eq!(pairs[0].owner.references[8], 1004);

    let mut separated = b2_face_node_5f_stream();
    separated.extend_from_slice(&[0xb2, 0x03, 0x2e, 0x01, 0x05, 0x05]);
    separated.extend_from_slice(&b2_owner_packet_stream());
    assert!(crate::families::b2::records::b2_adjacent_face_owners(&separated).is_empty());
}

#[test]
fn b2_secondary_face_node_terminal_requires_all_compact_owner() {
    let secondary = b2_adjacent_secondary_face_owner_stream();
    let pairs = crate::families::b2::records::b2_adjacent_face_owners(&secondary);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].face_node.terminal, [0x03, 0x03]);
    assert_eq!(pairs[0].face_node.target, 278);
    assert_eq!(pairs[0].owner.references[8], 279);

    let owner_start = secondary
        .windows(3)
        .position(|window| window == [0xb2, 0x03, 0x62])
        .expect("owner frame");
    let mut tagged = b2_adjacent_face_owner_stream();
    let tagged_owner_start = tagged
        .windows(3)
        .position(|window| window == [0xb2, 0x03, 0x62])
        .expect("tagged owner frame");
    tagged[tagged_owner_start - 1] = 0x03;
    assert!(crate::families::b2::records::b2_adjacent_face_owners(&tagged).is_empty());

    let mut unknown_terminal = secondary;
    unknown_terminal[owner_start - 1] = 0x07;
    assert!(crate::families::b2::records::b2_adjacent_face_owners(&unknown_terminal).is_empty());
}

#[test]
fn b2_revolution_profile_requires_one_exact_circle_interval() {
    let stream = b2_resolved_revolution_stream();
    let resolved = crate::families::b2::records::b2_resolved_revolutions(&stream);
    let [resolved] = resolved.as_slice() else {
        panic!("one resolved revolution profile")
    };
    assert_eq!(
        resolved.revolution.profile_range.endpoints(),
        resolved.profile.range.endpoints()
    );
    assert_eq!(resolved.revolution_index, 0);

    let mut unmatched_prefix = b2_revolution_stream();
    unmatched_prefix[120..128].copy_from_slice(&(-5.0f64).to_le_bytes());
    unmatched_prefix.extend_from_slice(&stream);
    let resolved = crate::families::b2::records::b2_resolved_revolutions(&unmatched_prefix);
    let [resolved] = resolved.as_slice() else {
        panic!("one resolved revolution after unmatched prefix")
    };
    assert_eq!(resolved.revolution_index, 1);

    let mut ambiguous = stream.clone();
    ambiguous.splice(0..0, stream[..57].iter().copied());
    assert!(crate::families::b2::records::b2_resolved_revolutions(&ambiguous).is_empty());

    let mut mismatched = stream;
    mismatched[40..48].copy_from_slice(&10.0f64.to_le_bytes());
    assert!(crate::families::b2::records::b2_resolved_revolutions(&mismatched).is_empty());

    let mut signed_zero_mismatch = b2_resolved_revolution_stream();
    signed_zero_mismatch[32..40].copy_from_slice(&0.0f64.to_le_bytes());
    signed_zero_mismatch[177..185].copy_from_slice(&(-0.0f64).to_le_bytes());
    assert!(
        crate::families::b2::records::b2_resolved_revolutions(&signed_zero_mismatch).is_empty()
    );
}

#[test]
fn b2_revolution_profile_reference_does_not_disambiguate_equal_intervals() {
    let mut first = b2_circle_stream();
    first[6..8].copy_from_slice(&0x9999u16.to_le_bytes());
    first[32..40].copy_from_slice(&(-4.0f64).to_le_bytes());
    first[40..48].copy_from_slice(&9.0f64.to_le_bytes());
    let mut second = b2_circle_stream();
    second[32..40].copy_from_slice(&(-4.0f64).to_le_bytes());
    second[40..48].copy_from_slice(&9.0f64.to_le_bytes());
    let mut stream = first;
    stream.extend_from_slice(&second);
    stream.extend_from_slice(&b2_revolution_stream());

    let resolved_revolutions = crate::families::b2::records::b2_resolved_revolutions(&stream);
    assert!(resolved_revolutions.is_empty());
}

#[test]
fn b2_line_profile_parser_requires_its_complete_fixed_metric_grammar() {
    let valid = b2_line_profile_stream();
    for (offset, bytes) in [
        (3, vec![0x50]),
        (5 + 3 * 8, 2.0f64.to_le_bytes().to_vec()),
        (5 + 6 * 8, 0.0f64.to_le_bytes().to_vec()),
        (5 + 6 * 8, 2.5f64.to_le_bytes().to_vec()),
        (5 + 7 * 8, 10.0f64.to_le_bytes().to_vec()),
        (5, f64::NAN.to_le_bytes().to_vec()),
    ] {
        let mut invalid = valid.clone();
        invalid.splice(offset..offset + bytes.len(), bytes);
        assert!(crate::families::b2::records::b2_line_profiles(&invalid).is_empty());
    }
}

#[test]
fn b2_torus_parser_rejects_invalid_frames_and_nonpositive_scales() {
    let mut stream = b2_torus_stream();
    stream[5 + 6 * 8..5 + 7 * 8].copy_from_slice(&1.0f64.to_le_bytes());
    assert!(crate::families::b2::records::b2_tori(&stream).is_empty());

    let mut stream = b2_torus_stream();
    stream[5 + 23 * 8..5 + 24 * 8].copy_from_slice(&0.0f64.to_le_bytes());
    assert!(crate::families::b2::records::b2_tori(&stream).is_empty());

    let mut stream = b2_torus_stream();
    stream[5 + 15 * 8..5 + 16 * 8].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(crate::families::b2::records::b2_tori(&stream).is_empty());

    let mut stream = b2_torus_stream();
    stream[5 + 16 * 8..5 + 17 * 8].copy_from_slice(&std::f64::consts::FRAC_PI_4.to_le_bytes());
    assert!(crate::families::b2::records::b2_tori(&stream).is_empty());
}

fn set_record_value(stream: &mut [u8], index: usize, value: f64) {
    stream[5 + index * 8..5 + (index + 1) * 8].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn b2_torus_parser_gates_the_axis_by_the_componentwise_right_handed_cross_product() {
    let long = 1.0 + 4.0e-13;
    let mut stream = b2_torus_stream();
    set_record_value(&mut stream, 7, long);
    set_record_value(&mut stream, 10, 1.0e-12);
    set_record_value(&mut stream, 11, long);
    let [torus] = crate::families::b2::records::b2_tori(&stream)
        .try_into()
        .expect("the cross product deviates from the axis by 1e-12");
    let [y, axis] = [torus.direction_y.get(), torus.frame.axis().get()];
    assert!((y[0] * axis[0] + y[1] * axis[1] + y[2] * axis[2]).abs() > 1.0e-12);
    assert_eq!(torus.frame.reference().get(), [1.0, 0.0, 0.0]);
    assert_eq!(axis, [0.0, 1.0e-12, long]);

    let quarter = 2.0_f64.powi(-40);
    let mut stream = b2_torus_stream();
    set_record_value(&mut stream, 10, 2.0e-12);
    assert!(crate::families::b2::records::b2_tori(&stream).is_empty());
    let mut stream = b2_torus_stream();
    set_record_value(&mut stream, 9, quarter);
    set_record_value(&mut stream, 10, quarter);
    let [torus] = crate::families::b2::records::b2_tori(&stream)
        .try_into()
        .expect("each cross-product component is within 1e-12 of the axis");
    assert_eq!(torus.frame.axis().get(), [quarter, quarter, 1.0]);
}

#[test]
fn b2_frames_refuse_transverse_directions_that_are_not_perpendicular() {
    let skew = 2.0e-12;
    let mut torus = b2_torus_stream();
    set_record_value(&mut torus, 6, skew);
    assert!(crate::families::b2::records::b2_tori(&torus).is_empty());
    let mut sphere = b2_sphere_stream();
    set_record_value(&mut sphere, 6, 5.0 * skew);
    assert!(crate::families::b2::records::b2_spheres(&sphere).is_empty());
    let mut cone = b2_cone_stream();
    set_record_value(&mut cone, 6, skew);
    assert!(crate::families::b2::records::b2_cones(&cone).is_empty());
    let mut revolution = b2_revolution_stream();
    revolution[56..64].copy_from_slice(&skew.to_le_bytes());
    assert!(crate::families::b2::records::b2_revolutions(&revolution).is_empty());

    let mut sphere = b2_sphere_stream();
    set_record_value(&mut sphere, 6, 5.0 * 2.0_f64.powi(-40));
    assert_eq!(crate::families::b2::records::b2_spheres(&sphere).len(), 1);
    assert_eq!(
        crate::families::b2::records::b2_cones(&b2_cone_stream()).len(),
        1
    );
    assert_eq!(
        crate::families::b2::records::b2_revolutions(&b2_revolution_stream()).len(),
        1
    );
}

#[test]
fn b2_sphere_parser_validates_tiny_radius_scaled_frame() {
    let tiny = 1e-200_f64;
    let mut stream = b2_sphere_stream();
    for (index, value) in [tiny, 0.0, 0.0, 0.0, tiny, 0.0, 0.0, 0.0, tiny]
        .into_iter()
        .enumerate()
    {
        stream[5 + (3 + index) * 8..5 + (4 + index) * 8].copy_from_slice(&value.to_le_bytes());
    }
    stream[5 + 12 * 8..5 + 13 * 8].copy_from_slice(&tiny.to_le_bytes());
    stream[5 + 17 * 8..5 + 18 * 8].copy_from_slice(&tiny.to_le_bytes());
    let chart_origin = tiny * (1.0 - std::f64::consts::PI);
    stream[5 + 18 * 8..5 + 19 * 8].copy_from_slice(&chart_origin.to_le_bytes());
    let [sphere] = crate::families::b2::records::b2_spheres(&stream)
        .try_into()
        .expect("tiny sphere frame");
    assert_eq!(sphere.radius.get(), tiny);
    assert_eq!(sphere.frame.reference().get(), [1.0, 0.0, 0.0]);
    assert_eq!(sphere.direction_y.get(), [0.0, 1.0, 0.0]);
    assert_eq!(sphere.frame.axis().get(), [0.0, 0.0, 1.0]);

    stream[5 + 3 * 8..5 + 4 * 8].copy_from_slice(&(2.0 * tiny).to_le_bytes());
    assert!(crate::families::b2::records::b2_spheres(&stream).is_empty());
}

#[test]
fn b2_sphere_parser_accepts_radius_scaled_chart_origin_roundoff() {
    let radius = 30.0_f64;
    let az = [std::f64::consts::PI - 0.1, std::f64::consts::PI + 0.1];
    let expected = radius * ((az[0] + az[1]) * 0.5 - std::f64::consts::PI);
    let mut stream = b2_sphere_stream();
    for (index, value) in [radius, 0.0, 0.0, 0.0, radius, 0.0, 0.0, 0.0, radius]
        .into_iter()
        .enumerate()
    {
        stream[5 + (3 + index) * 8..5 + (4 + index) * 8].copy_from_slice(&value.to_le_bytes());
    }
    stream[5 + 12 * 8..5 + 13 * 8].copy_from_slice(&radius.to_le_bytes());
    stream[5 + 13 * 8..5 + 14 * 8].copy_from_slice(&az[0].to_le_bytes());
    stream[5 + 14 * 8..5 + 15 * 8].copy_from_slice(&az[1].to_le_bytes());
    stream[5 + 17 * 8..5 + 18 * 8].copy_from_slice(&radius.to_le_bytes());
    stream[5 + 18 * 8..5 + 19 * 8].copy_from_slice(&(expected + 1.0e-14).to_le_bytes());
    assert_eq!(crate::families::b2::records::b2_spheres(&stream).len(), 1);

    // 2-ULP roundoff past expected origin is accepted.
    stream[5 + 18 * 8..5 + 19 * 8].copy_from_slice(&(expected + 2.0e-14).to_le_bytes());
    assert_eq!(crate::families::b2::records::b2_spheres(&stream).len(), 1);

    // Uncentered chart origin whose full-turn domain still contains [az_lo*crad, az_hi*crad] is accepted.
    let uncentered = expected + 0.025 * radius;
    stream[5 + 18 * 8..5 + 19 * 8].copy_from_slice(&uncentered.to_le_bytes());
    assert_eq!(crate::families::b2::records::b2_spheres(&stream).len(), 1);

    // A chart origin placing the active azimuth outside [origin, origin + TAU*crad] is rejected.
    let out_of_turn = az[0] * radius + 1.0;
    stream[5 + 18 * 8..5 + 19 * 8].copy_from_slice(&out_of_turn.to_le_bytes());
    assert!(crate::families::b2::records::b2_spheres(&stream).is_empty());

    // Latitude 1 ULP past FRAC_PI_2 is rounding and is accepted.
    stream[5 + 18 * 8..5 + 19 * 8].copy_from_slice(&expected.to_le_bytes());
    let lat_hi = std::f64::consts::FRAC_PI_2.next_up();
    stream[5 + 16 * 8..5 + 17 * 8].copy_from_slice(&lat_hi.to_le_bytes());
    assert_eq!(crate::families::b2::records::b2_spheres(&stream).len(), 1);

    // Unframed garbage payloads matching b2 03 28/29/2a/2b produce no refusal notes.
    let junk = [
        0xb2, 0x03, 0x29, 4, 5, 1, 2, 3, 4, // wrong cone length
        0xb2, 0x03, 0x2b, 4, 5, 1, 2, 3, 4, // wrong torus length
        0xb2, 0x03, 0x2a, 4, 5, 1, 2, 3, 4, // wrong sphere length
        0xb2, 0x03, 0x28, 26, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0xc0, // invalid mask bits
    ];
    let records = crate::wire::records::consolidated_records(&junk);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let _ =
        crate::families::b2::records::b2_cones_with_refusals(&junk, &records, Some(&mut refusal));
    let _ =
        crate::families::b2::records::b2_tori_with_refusals(&junk, &records, Some(&mut refusal));
    let _ =
        crate::families::b2::records::b2_spheres_with_refusals(&junk, &records, Some(&mut refusal));
    let _ = crate::families::b2::records::b2_cylinders_with_refusals(
        &junk,
        &records,
        Some(&mut refusal),
    );
    assert!(
        refusal.take_notes().is_empty(),
        "unframed byte-scan hits must not emit refusal notes"
    );
}

fn b2_spatial_circle_stream() -> Vec<u8> {
    let cosine = 0.696_706_709_347_165_3_f64;
    let sine = 0.717_356_090_899_522_8_f64;
    let values = [
        17.0,
        23.0,
        13.0,
        cosine,
        -sine,
        0.0,
        sine,
        cosine,
        -0.0,
        7.0,
        0.0,
        11.2,
        1.0,
        -16.391_148_575_128_55,
    ];
    let mut record = vec![0xb2, 0x03, 0x0f, 112, 0x05];
    for value in values {
        record.extend_from_slice(&value.to_le_bytes());
    }
    record
}

mod carrier_records;
mod owner_incidence;
mod rolling_ball_constructions;
mod spatial_and_consolidated;

mod plane_carriers;

#[test]
fn a_torus_whose_tube_passes_its_axis_states_the_outer_part_of_the_tube() {
    let limit = (-2.0_f64 / 7.0).acos();
    let mut stream = b2_torus_stream();
    for (index, value) in [
        (12, 2.0),
        (13, 7.0),
        (18, 0.25),
        (19, limit),
        (20, -limit),
        (21, limit),
    ] {
        set_record_value(&mut stream, index, value);
    }
    assert_eq!(crate::families::b2::records::b2_tori(&stream).len(), 1);

    set_record_value(&mut stream, 20, -std::f64::consts::PI);
    set_record_value(&mut stream, 21, std::f64::consts::PI);
    assert!(crate::families::b2::records::b2_tori(&stream).is_empty());
}

#[test]
fn a_torus_states_its_major_chart_from_zero_or_from_one_turn_before_it() {
    for (shift, accepted) in [
        (0.0, true),
        (-std::f64::consts::TAU, true),
        (std::f64::consts::TAU, false),
        (-1.0, false),
    ] {
        let mut stream = b2_torus_stream();
        set_record_value(&mut stream, 24, shift);
        assert_eq!(
            crate::families::b2::records::b2_tori(&stream).len(),
            usize::from(accepted),
            "shift {shift}"
        );
    }
}

#[test]
fn b2_tori_accept_left_handed_frame() {
    let mut stream = b2_torus_stream();
    set_record_value(&mut stream, 11, -1.0);
    let tori = crate::families::b2::records::b2_tori(&stream);
    assert_eq!(tori.len(), 1, "left-handed torus frame must be accepted");
    assert!(tori[0].is_left_handed());
}

#[test]
fn a_later_record_at_an_earlier_address_is_not_a_backward_identity() {
    let (stream, _, owner_pos) = b2_width_coded_owner_with_allocation_stream();
    let mut bytes = stream[owner_pos..].to_vec();
    // The records take the addresses 5, 1, and 3.
    bytes[4] = 4 * 5 + 1;
    bytes.extend(crate::test_support::test_b2::b2_frame(
        0x18,
        4 * 3 + 3,
        &[0],
    ));
    bytes.extend(crate::test_support::test_b2::b2_frame_advancing(
        0x5e,
        2,
        &[0],
    ));
    let records = crate::wire::records::consolidated_records(&bytes);

    assert!(super::b2_owner_identity_targets_from_records(&bytes, &records).is_empty());
}

#[test]
fn a_circle_revolved_between_other_limit_ordinals_is_reported() {
    let mut stream = b2_resolved_revolution_stream();
    let ordinals = stream.len() - 0xae + 131;
    stream[ordinals] = 0x09;
    let records = crate::wire::records::consolidated_records(&stream);
    let mut refusal = crate::nurbs::LaneRefusals::new();

    let resolved = crate::families::b2::records::b2_resolved_revolutions_with_refusals(
        &stream,
        &records,
        Some(&mut refusal),
    );

    assert!(resolved.is_empty());
    let unread = crate::loss::CatiaLossCode::GeometryProfileLimitOrdinalsUnread.kind();
    assert!(refusal.take_notes().iter().any(|note| note.code == unread));
}
