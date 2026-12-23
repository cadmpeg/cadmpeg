// SPDX-License-Identifier: Apache-2.0
//! Record-decoder tests for the `e5` family over synthetic byte fixtures.

#![allow(clippy::doc_markdown)]
use cadmpeg_ir::geometry::SolvedCurveGeometry;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use crate::test_support::test_b5::{coordinates, finite_pair};
use crate::test_support::test_bytes::{le_f32, le_f64};
use crate::test_support::test_container::object_main_catpart;
use crate::test_support::test_e5::{
    append_e5_record, e5_catpart, e5_circle_stream, e5_d8_rolling_ball_stream, e5_plane_stream,
    e5_plane_stream_with_transform_scalars, e5_torus_stream, e5_torus_topology_stream,
    e5_two_plane_bodies_stream, e5_uv_line_payload, unit_square_vertex_table,
};
use crate::variant::Variant;
use crate::CatiaCodec;

macro_rules! e5_test_context {
    ($ctx:ident) => {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let ($ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
            .expect("build the decode context");
        let _ = &$ctx;
    };
}

#[test]
fn e5_circle_parser_reads_framed_carrier() {
    let stream = e5_circle_stream();
    let circles = crate::families::e5::records::e5_circles(&stream);
    assert_eq!(circles.len(), 1);
    match &circles[0].geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let radius = circle_curve.radius().get();
            assert_eq!(center, cadmpeg_ir::math::Point3::new(10.0, 20.0, 30.0));
            assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
            assert_eq!(radius, 2.5);
        }
        other => panic!("expected circle, got {other:?}"),
    }
    let surfaces = crate::families::e5::records::e5_surfaces(
        &stream,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("decode the E5 surfaces");
    assert!(
        matches!(surfaces[0].geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) if { cylinder_surface.radius().get() == 2.5 })
    );

    let mut small = e5_circle_stream();
    small[86..94].copy_from_slice(&f64::from_bits(1).to_le_bytes());
    assert_eq!(crate::families::e5::records::e5_circles(&small).len(), 1);
    assert!(crate::families::e5::records::e5_surfaces(
        &small,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new()
    )
    .expect("decode the E5 surfaces")
    .is_empty());

    let mut zero = e5_circle_stream();
    zero[86..94].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(crate::families::e5::records::e5_circles(&zero).is_empty());
    assert!(crate::families::e5::records::e5_surfaces(
        &zero,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new()
    )
    .expect("decode the E5 surfaces")
    .is_empty());
}

#[test]
fn e5_edge_parser_reads_u24_reference_tokens() {
    let mut record = vec![0u8; 13];
    record[..3].copy_from_slice(&[0xe5, 0x0d, 0x03]);
    record[3] = 0xff;
    let payload = [
        0x85, 0x38, 1, 2, 3, 0x38, 4, 5, 6, 0x38, 7, 8, 9, 0x80, 0x80, 0x21,
    ];
    record[5..7].copy_from_slice(
        &(u16::try_from(payload.len()).expect("fixture value fits u16")).to_le_bytes(),
    );
    record.extend_from_slice(&payload);

    let edges = crate::families::e5::records::e5_edges(&record);
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].start_vertex, 0x06_0504);
    assert_eq!(edges[0].end_vertex, 0x09_0807);
}

#[test]
fn e5_topology_follows_face_loop_and_serialized_edge_members() {
    e5_test_context!(ctx);
    let mut bytes = Vec::new();
    for id in [10u32, 20, 30] {
        append_e5_record(&mut bytes, 0xfe, id, &[]);
    }
    for (id, start, end, bound) in [
        (100u8, 10u8, 20u8, [210u8, 0]),
        (101, 20, 30, [211, 0]),
        (102, 30, 10, [212, 0]),
    ] {
        let mut payload = vec![0x85, 0x08, 200, 0x08, start, 0x08, end];
        payload.extend_from_slice(&[0x18, bound[0], bound[1], 0x18, bound[0], bound[1], 0x21]);
        append_e5_record(&mut bytes, 0xff, u32::from(id), &payload);
    }
    for (id, surface, offset) in [
        (400u32, 500u16, 0.0),
        (401, 500, 1.0),
        (402, 500, 2.0),
        (410, 501, 0.0),
        (411, 501, 1.0),
        (412, 501, 2.0),
    ] {
        append_e5_record(&mut bytes, 0x96, id, &e5_uv_line_payload(surface, offset));
    }
    let mut jet = vec![0x81, 0x18];
    jet.extend_from_slice(&500u16.to_le_bytes());
    for value in [5u32, 0, 0, 2, 0, 0, 0] {
        jet.extend_from_slice(&value.to_le_bytes());
    }
    jet.extend_from_slice(&le_f64(1.0));
    for value in [6u32, 6, 2] {
        jet.extend_from_slice(&value.to_le_bytes());
    }
    for values in [[1.0f64, 0.0], [0.0, 1.0], [0.0, -1.0], [1.0, 0.0]] {
        for value in values {
            jet.extend_from_slice(&le_f64(value));
        }
    }
    jet.extend_from_slice(&1u16.to_le_bytes());
    for values in [[-1.0f64, 0.0], [0.0, -1.0]] {
        for value in values {
            jet.extend_from_slice(&le_f64(value));
        }
    }
    jet.extend_from_slice(&le_f64(0.0));
    jet.extend_from_slice(&le_f64(1.0));
    append_e5_record(&mut bytes, 0xa0, 403, &jet);
    let mut support_payload = vec![0x82, 0x18, 144, 1, 0x18, 154, 1, 0x81, 3, 0];
    support_payload.extend_from_slice(&le_f64(-10.0));
    support_payload.extend_from_slice(&le_f64(10.0));
    for value in [0.0_f64, -10.0, 10.0, 1.0, 0.0, -10.0, 10.0, 0.0] {
        support_payload.extend_from_slice(&le_f64(value));
    }
    support_payload.extend_from_slice(&0_u32.to_le_bytes());
    append_e5_record(&mut bytes, 0xc1, 200, &support_payload);
    for (bound, pcurves) in [
        (210u32, [400u16, 410]),
        (211, [401, 411]),
        (212, [402, 412]),
    ] {
        let mut bound_payload = vec![0x82];
        for pcurve in pcurves {
            bound_payload.push(0x18);
            bound_payload.extend_from_slice(&pcurve.to_le_bytes());
        }
        bound_payload.push(0x82);
        bound_payload.extend_from_slice(&le_f64(0.5));
        bound_payload.extend_from_slice(&1_u32.to_le_bytes());
        bound_payload.extend_from_slice(&le_f64(0.5));
        bound_payload.extend_from_slice(&1_u32.to_le_bytes());
        append_e5_record(&mut bytes, 0x0e, bound, &bound_payload);
    }
    let mut bound_payload = vec![0x82, 0x18, 144, 1, 0x08, 200, 0x82];
    for (parameter, code) in [(0.25f64, 1u32), (0.75, 7)] {
        bound_payload.extend_from_slice(&le_f64(parameter));
        bound_payload.extend_from_slice(&code.to_le_bytes());
    }
    append_e5_record(&mut bytes, 0x0e, 900, &bound_payload);
    let mut loop_payload = vec![
        0x87, 0x18, 144, 1, 0x08, 100, 0x18, 145, 1, 0x08, 101, 0x18, 146, 1, 0x08, 102, 0x18, 244,
        1, 0x83,
    ];
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0] {
        loop_payload.extend_from_slice(&sign.to_le_bytes());
    }
    append_e5_record(&mut bytes, 0x09, 300, &loop_payload);
    let mut reverse_loop_payload = vec![
        0x87, 0x18, 154, 1, 0x08, 100, 0x18, 156, 1, 0x08, 102, 0x18, 155, 1, 0x08, 101, 0x18, 245,
        1, 0x83,
    ];
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0] {
        reverse_loop_payload.extend_from_slice(&sign.to_le_bytes());
    }
    append_e5_record(&mut bytes, 0x09, 301, &reverse_loop_payload);
    append_e5_record(&mut bytes, 0xcc, 500, &[]);
    append_e5_record(&mut bytes, 0xcc, 501, &[]);
    append_e5_record(
        &mut bytes,
        0x00,
        600,
        &[0x82, 0x18, 244, 1, 0x18, 44, 1, 0x01, 0x00],
    );
    append_e5_record(
        &mut bytes,
        0x00,
        601,
        &[0x82, 0x18, 245, 1, 0x18, 45, 1, 0x01, 0x00],
    );
    append_e5_record(
        &mut bytes,
        0x08,
        700,
        &[
            0x82, 0x18, 88, 2, 0x18, 89, 2, 0x82, 1, 0, 255, 255, 1, 0, 255, 255,
        ],
    );
    append_e5_record(&mut bytes, 0x01, 800, &[0x81, 0x18, 188, 2]);

    let topology = crate::families::e5::graph::parse_topology(&bytes).expect("E5 graph");
    assert_eq!(topology.faces.len(), 2);
    assert_eq!(topology.faces[0].surface, 500);
    assert_eq!(
        topology.faces[0].loops[0]
            .members
            .iter()
            .map(|member| member.edge_use)
            .collect::<Vec<_>>(),
        vec![100, 101, 102]
    );
    assert_eq!(
        topology.faces[0].loops[0]
            .members
            .iter()
            .map(|member| member.reversed)
            .collect::<Vec<_>>(),
        vec![false, false, false]
    );
    assert!(topology.faces[0].loops[0].outer);
    assert_eq!(
        topology.faces[0].loops[0]
            .resolved_members()
            .unwrap()
            .iter()
            .map(|member| (member.serialized_index, member.reversed))
            .collect::<Vec<_>>(),
        vec![(0, false), (1, false), (2, false)]
    );
    assert_eq!(
        topology.faces[1].loops[0]
            .resolved_members()
            .unwrap()
            .iter()
            .map(|member| (member.serialized_index, member.reversed))
            .collect::<Vec<_>>(),
        vec![(0, true), (1, true), (2, true)]
    );
    assert_eq!(
        topology.bodies[0]
            .faces
            .iter()
            .map(|face| face.record_id)
            .collect::<Vec<_>>(),
        vec![600, 601]
    );
    assert_eq!(topology.pcurves.len(), 6);
    assert!(!topology.pcurves.contains_key(&403));
    assert!(!topology.bounds.contains_key(&900));
    assert!(matches!(
        topology.pcurves[&400],
        crate::families::e5::graph::E5Pcurve::Line { direction, .. }
            if direction == finite_pair([1.0, 0.0])
    ));
    assert_eq!(topology.curve_supports[&200].pcurves(), &[400, 410]);
    assert!(matches!(
        &topology.curve_supports[&200],
        crate::families::e5::support::E5EdgeSupport::Read(support)
            if support.range == finite_pair([-10.0, 10.0])
    ));

    let mut missing_support = bytes.clone();
    let support_start = missing_support
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0xc1])
        .expect("curve-support record");
    missing_support[support_start + 3] = 0x7f;
    assert!(crate::families::e5::graph::parse_topology(&missing_support).is_none());

    let mut unread_program = bytes.clone();
    let mode = support_start + 13 + 8;
    assert_eq!(unread_program[mode - 1], 0x81);
    unread_program[mode] = 2;
    let unread = crate::families::e5::graph::parse_topology(&unread_program)
        .expect("the facet references close the support");
    assert_eq!(unread.curve_supports[&200].pcurves(), &[400, 410]);
    assert_eq!(
        crate::families::e5::graph::unread_support_programs(&unread),
        1
    );
    assert_eq!(
        crate::families::e5::graph::unread_support_programs(&topology),
        0
    );

    let mut missing_support_pcurve = bytes.clone();
    let support_start = missing_support_pcurve
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0xc1])
        .expect("curve-support record");
    missing_support_pcurve[support_start + 15..support_start + 17].copy_from_slice(&[0xff, 0x0f]);
    assert!(crate::families::e5::graph::parse_topology(&missing_support_pcurve).is_none());

    let mut missing_bounds = bytes.clone();
    let bounds_start = missing_bounds
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0x0e])
        .expect("parameter-bound record");
    missing_bounds[bounds_start + 3] = 0x7f;
    assert!(crate::families::e5::graph::parse_topology(&missing_bounds).is_none());

    let mut missing_pcurve_surface = bytes;
    let pcurve_start = missing_pcurve_surface
        .windows(13)
        .position(|window| {
            window.starts_with(&[0xe5, 0x0d, 0x03, 0x96])
                && u32::from_le_bytes(window[9..13].try_into().unwrap()) == 410
        })
        .expect("support pcurve record");
    missing_pcurve_surface[pcurve_start + 14..pcurve_start + 17]
        .copy_from_slice(&[0x18, 0x84, 0x03]);
    assert!(crate::families::e5::graph::parse_topology(&missing_pcurve_surface).is_none());
}

#[test]
fn e5_surface_parser_reads_framed_torus() {
    let surfaces = crate::families::e5::records::e5_surfaces(
        &e5_torus_stream(),
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("decode the E5 surfaces");
    assert_eq!(surfaces.len(), 1);
    match &surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center();
            let axis = torus_surface.frame().axis().as_raw();
            let ref_direction = torus_surface.frame().reference().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            assert_eq!(*center, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
            assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
            assert_eq!(
                *ref_direction,
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
            );
            assert_eq!((major_radius, minor_radius), (12.0, 2.0));
        }
        other => panic!("expected torus, got {other:?}"),
    }

    let mut large = e5_torus_stream();
    large[110..118].copy_from_slice(&2_000_000.0_f64.to_le_bytes());
    large[118..126].copy_from_slice(&1_500_000.0_f64.to_le_bytes());
    assert!(matches!(
        crate::families::e5::records::e5_surfaces(
            &large, &|at| at, &mut crate::nurbs::LaneRefusals::new()
        ).expect("decode the E5 surfaces")[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface))
    if {
        (torus_surface.major_radius().get() == 2_000_000.0)
            && (torus_surface.minor_radius().get() == 1_500_000.0)
    }));

    let mut tiny = e5_torus_stream();
    tiny[110..118].copy_from_slice(&f64::from_bits(1).to_le_bytes());
    tiny[118..126].copy_from_slice(&f64::from_bits(1).to_le_bytes());
    assert!(crate::families::e5::records::e5_surfaces(
        &tiny,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new()
    )
    .expect("decode the E5 surfaces")
    .is_empty());
}

#[test]
fn e5_plane_parser_reads_origin_bounds_and_zero_mask_axes() {
    let planes = crate::families::e5::records::e5_planes(&e5_plane_stream());
    assert_eq!(planes.len(), 1);
    assert_eq!(planes[0].record_id, 42);
    assert_eq!(coordinates(planes[0].origin), [1.0, 2.0, 3.0]);
    assert_eq!(planes[0].u_range, [-4.0, 7.0]);
    assert_eq!(planes[0].v_range, [-2.0, 9.0]);
    let (u_axis, v_axis) = planes[0].axes;
    assert_eq!(
        [u_axis.as_raw().x, u_axis.as_raw().y, u_axis.as_raw().z],
        [0.0, 0.0, 1.0]
    );
    assert_eq!(
        [v_axis.as_raw().x, v_axis.as_raw().y, v_axis.as_raw().z],
        [1.0, 0.0, 0.0]
    );
}

#[test]
fn e5_plane_parser_refuses_a_lane_that_does_not_match_its_mask() {
    for scalar_count in [2, 3, 5] {
        let planes = crate::families::e5::records::e5_planes(
            &e5_plane_stream_with_transform_scalars(scalar_count),
        );
        assert!(planes.is_empty(), "payload {} bytes", 58 + 8 * scalar_count);
    }
}

#[test]
fn e5_plane_parser_reads_unmasked_121_byte_axes() {
    let mut payload = vec![0x80];
    for value in [
        1.0, 2.0, 3.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, -4.0, 7.0, -2.0, 9.0,
    ] {
        payload.extend_from_slice(&le_f64(value));
    }
    assert_eq!(payload.len(), 121);
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, 0xc8, 7, &payload);
    let planes = crate::families::e5::records::e5_planes(&bytes);
    assert_eq!(planes.len(), 1);
    assert_eq!(coordinates(planes[0].origin), [1.0, 2.0, 3.0]);
    assert_eq!(planes[0].u_range, [-4.0, 7.0]);
    assert_eq!(planes[0].v_range, [-2.0, 9.0]);
    let (u_axis, v_axis) = planes[0].axes;
    assert_eq!(
        [u_axis.as_raw().x, u_axis.as_raw().y, u_axis.as_raw().z],
        [0.0, 0.0, 1.0]
    );
    assert_eq!(
        [v_axis.as_raw().x, v_axis.as_raw().y, v_axis.as_raw().z],
        [1.0, 0.0, 0.0]
    );
}

#[test]
fn e5_vertices_exclude_marker_like_record_payload_bytes() {
    let mut false_vertex = vec![0x05, 0x08, 0x01];
    for value in [90.0f32, 91.0, 92.0] {
        false_vertex.extend_from_slice(&le_f32(value));
    }
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xc0, 1, &false_vertex);
    stream.extend_from_slice(&[0x05, 0x08, 0x01]);
    for value in [1.0f32, 2.0, 3.0] {
        stream.extend_from_slice(&le_f32(value));
    }
    append_e5_record(&mut stream, 0xfe, 2, &[]);

    let vertices = crate::families::e5::records::e5_vertices(&stream, 1);
    assert_eq!(vertices.len(), 1);
    assert_eq!(vertices[0], cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
}

#[test]
fn e5_vertices_reject_multiple_matching_coordinate_runs() {
    let mut stream = Vec::new();
    for (record_id, coordinate) in [(1, 1.0f32), (2, 2.0)] {
        append_e5_record(&mut stream, 0xfe, record_id, &[]);
        stream.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in [coordinate, 0.0, 0.0] {
            stream.extend_from_slice(&le_f32(value));
        }
    }
    append_e5_record(&mut stream, 0xfe, 3, &[]);

    assert!(crate::families::e5::records::e5_vertices(&stream, 1).is_empty());
}

#[test]
fn e5_vertices_concatenate_a_complete_split_roster() {
    let mut stream = Vec::new();
    for (record_id, coordinates) in [(1, [1.0f32, 2.0]), (2, [3.0, 4.0])] {
        append_e5_record(&mut stream, 0xfe, record_id, &[]);
        for coordinate in coordinates {
            stream.extend_from_slice(&[0x05, 0x08, 0x01]);
            for value in [coordinate, 0.0, 0.0] {
                stream.extend_from_slice(&le_f32(value));
            }
        }
    }
    append_e5_record(&mut stream, 0xfe, 3, &[]);

    let vertices = crate::families::e5::records::e5_vertices(&stream, 4);
    assert_eq!(
        vertices.iter().map(|point| point.x).collect::<Vec<_>>(),
        vec![1.0, 2.0, 3.0, 4.0]
    );
    assert_eq!(
        crate::families::e5::decode::governing_e5_vertices(&stream, 4)
            .iter()
            .map(|point| point.x)
            .collect::<Vec<_>>(),
        vec![1.0, 2.0, 3.0, 4.0]
    );
}

#[test]
fn e5_governing_run_selects_the_unique_population_match() {
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xfe, 1, &[]);
    stream.extend_from_slice(&[0x05, 0x08, 0x01]);
    for value in [9.0f32, 0.0, 0.0] {
        stream.extend_from_slice(&le_f32(value));
    }
    append_e5_record(&mut stream, 0xfe, 2, &[]);
    for coordinate in [1.0f32, 2.0] {
        stream.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in [coordinate, 0.0, 0.0] {
            stream.extend_from_slice(&le_f32(value));
        }
    }
    append_e5_record(&mut stream, 0xfe, 3, &[]);

    let vertices = crate::families::e5::decode::governing_e5_vertices(&stream, 2);
    assert_eq!(
        vertices.iter().map(|point| point.x).collect::<Vec<_>>(),
        vec![1.0, 2.0]
    );
    assert!(crate::families::e5::records::e5_vertices(&stream, 2).is_empty());
}

#[test]
fn e5_governing_run_rejects_two_runs_of_the_population() {
    let mut stream = Vec::new();
    for (record_id, coordinate) in [(1, 1.0f32), (2, 2.0)] {
        append_e5_record(&mut stream, 0xfe, record_id, &[]);
        stream.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in [coordinate, 0.0, 0.0] {
            stream.extend_from_slice(&le_f32(value));
        }
    }
    append_e5_record(&mut stream, 0xfe, 3, &[]);

    assert!(crate::families::e5::decode::governing_e5_vertices(&stream, 1).is_empty());
}

#[test]
fn decode_e5_stream_transfers_circle_carrier() {
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, e5_catpart())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::E5Stream);
    let mut cur = Cursor::new(e5_catpart());
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 2);
    assert!(result.ir().geometry.edges.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Topology
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
    }));
    assert!(matches!(
        result.ir().geometry.curves[0].geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
    ));
    assert!(result.ir().native_unknowns("catia").unwrap()[0]
        .links
        .iter()
        .any(|link| link.as_str() == "catia:e5:surf#0"));
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn decode_e5_stream_transfers_standalone_d8_carrier() {
    const TEST_TOLERANCE: f64 = 1e-12;
    let mut stream = e5_d8_rolling_ball_stream();
    for id in 100..109 {
        append_e5_record(&mut stream, 0xfe, id, &[]);
    }
    let file = object_main_catpart(&stream);
    let mut cur = Cursor::new(file);
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .expect("E5 D8 decode");

    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    let [procedural] = result.ir().geometry.procedural_surfaces.as_slice() else {
        panic!("one standalone rolling-ball construction");
    };
    assert_eq!(
        result
            .ir()
            .geometry
            .procedural_surface_owner(&procedural.id),
        Some(&result.ir().geometry.surfaces[0].id)
    );
    let surface = &result.ir().geometry.surfaces[0];
    assert!(matches!(
        &surface.geometry,
        SurfaceGeometry::Procedural { construction, .. } if construction == &procedural.id
    ));
    assert!(matches!(
        procedural.definition(),
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet(jet)
            if jet.degree() == 5
            && jet.stations().iter().map(|station| station.knot.get()).collect::<Vec<_>>()
            == [2.0, 5.0]
            && jet.stations().iter().map(|station| station.multiplicity).collect::<Vec<_>>() == [6, 6]
            && jet.stations().len() == 2));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Topology
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
    }));
    let point = cadmpeg_ir::eval::model_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &cadmpeg_ir::index::ModelIndex::new_model_only(result.ir()),
        &surface.geometry,
        2.0,
        0.5,
    )
    .expect("D8 surface point");
    let expected = 2.0_f64.sqrt();
    assert!((point.x - expected).abs() < TEST_TOLERANCE);
    assert!((point.y - expected).abs() < TEST_TOLERANCE);
    assert!(point.z.abs() < TEST_TOLERANCE);

    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn e5_route_refuses_model_entity_before_first_point_append() {
    let file = object_main_catpart(&e5_torus_topology_stream());
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 1;
    let error = CatiaCodec
        .decode(
            &mut Cursor::new(file),
            &DecodeOptions {
                policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("raw preservation leaves no entity allowance for an E5 point");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA family model entity"
    ));
}

#[test]
fn e5_topology_refuses_entity_before_boundary_curve_append() {
    let file = object_main_catpart(&e5_torus_topology_stream());
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 10;
    let error = CatiaCodec
        .decode(
            &mut Cursor::new(file),
            &DecodeOptions {
                policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err(
            "one raw record, four points, four vertices and one surface fill the allowance",
        );
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA family model entity"
    ));
}

#[test]
fn decode_e5_stream_transfers_reference_closed_torus_topology() {
    e5_test_context!(ctx);
    let stream = e5_torus_topology_stream();
    crate::families::e5::graph::parse_topology(&stream).expect("generated E5 topology");
    let file = object_main_catpart(&stream);
    assert_eq!(
        crate::test_support::with_service_context(|ctx| crate::container::scan_bytes(
            ctx,
            file.clone()
        ))
        .expect("scan the container")
        .variant,
        Variant::E5Stream
    );

    let mut cur = Cursor::new(file);
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(
        result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id == result.ir().geometry.loops[0].face)
            .map(|face| face.loop_role(&result.ir().geometry.loops[0].id))
            .unwrap_or_default(),
        cadmpeg_ir::topology::LoopBoundaryRole::Outer
    );
    assert_eq!(result.ir().geometry.coedges.len(), 4);
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    assert_eq!(result.ir().geometry.pcurves.len(), 4);
    assert_eq!(result.ir().geometry.curves.len(), 4);
    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    assert!(matches!(
        result.ir().geometry.procedural_curves[0].definition(),
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
            family: cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric { .. },
            ..
        }
    ));
    assert!(result
        .ir()
        .geometry
        .edges
        .iter()
        .all(|edge| edge.curve().is_some() && edge.param_range().is_some()));
    assert!(result.report().losses.iter().all(|loss| {
        loss.code.category() != cadmpeg_ir::report::loss::LossCategory::Topology
            || loss.severity != cadmpeg_ir::report::Severity::Blocking
    }));
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| { loss.code.category() != cadmpeg_ir::report::loss::LossCategory::Topology }));

    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn an_unread_support_program_transfers_the_body_with_a_loss() {
    assert_unread_support_transfers(None);
}

#[test]
fn a_space_line_facet_transfers_the_body_with_a_loss() {
    assert_unread_support_transfers(Some(&[0x08, 0xfe]));
}

/// Decode a result whose boundary supports name a second facet: `co_facet`, or
/// the reference facet again.
fn assert_unread_support_transfers(co_facet: Option<&[u8]>) {
    const HEADER: usize = 13;
    const BOUNDARY_SUFFIX: usize = 3 + 16 + 12;
    let source = e5_torus_topology_stream();
    let mut stream = Vec::new();
    let mut copied = 0;
    let mut rewritten = 0;
    for span in crate::container::all_e5_record_spans(&source) {
        let record = &source[span.clone()];
        let payload = &record[HEADER..];
        if record[3] != 0xc0 || payload.first() != Some(&0x81) {
            continue;
        }
        stream.extend_from_slice(&source[copied..span.start]);
        copied = span.end;
        let reference = &payload[1..payload.len() - BOUNDARY_SUFFIX];
        let limits = &payload[payload.len() - 28..payload.len() - 12];
        let mut mode_two = vec![0x82];
        mode_two.extend_from_slice(reference);
        mode_two.extend_from_slice(co_facet.unwrap_or(reference));
        mode_two.extend_from_slice(&[0x81, 2, 0]);
        mode_two.extend_from_slice(limits);
        mode_two.extend_from_slice(&[0; 52]);
        let id = u32::from_le_bytes(record[9..HEADER].try_into().unwrap());
        append_e5_record(&mut stream, 0xc0, id, &mode_two);
        rewritten += 1;
    }
    stream.extend_from_slice(&source[copied..]);
    if co_facet.is_some() {
        let mut line = vec![0x80];
        for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0] {
            line.extend_from_slice(&value.to_le_bytes());
        }
        append_e5_record(&mut stream, 0x64, 0xfe, &line);
    }
    assert_eq!(rewritten, 4);

    let result = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .expect("E5 decode");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 4);
    let unread = crate::loss::CatiaLossCode::GeometryE5SupportProgramUnread.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == unread && loss.message.starts_with("4 curve supports")));
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn stored_vertex_tables_select_the_tied_rosters() {
    let decode = |tables: &[Vec<u8>]| {
        let mut stream = e5_two_plane_bodies_stream();
        for table in tables {
            stream.extend_from_slice(table);
        }
        CatiaCodec
            .decode(
                &mut Cursor::new(object_main_catpart(&stream)),
                &DecodeOptions::default(),
            )
            .expect("E5 decode")
    };
    let heights = |result: &cadmpeg_ir::codec::DecodeResult| {
        let mut heights: Vec<f64> = result
            .ir()
            .geometry
            .points
            .iter()
            .map(|point| point.position().get().z)
            .collect();
        heights.sort_by(f64::total_cmp);
        heights.dedup();
        heights
    };
    let charged = |result: &cadmpeg_ir::codec::DecodeResult, code: crate::loss::CatiaLossCode| {
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind())
    };
    let tie = crate::loss::CatiaLossCode::TopologyE5StageTie;
    let unread = crate::loss::CatiaLossCode::TopologyE5ResultUnread;

    for height in [0.0_f32, 10.0] {
        let one = decode(&[unit_square_vertex_table(&[height])]);
        assert_eq!(one.ir().geometry.bodies.len(), 1);
        assert_eq!(heights(&one), [f64::from(height)]);
        assert!(!charged(&one, tie) && !charged(&one, unread));
    }
    for tables in [
        vec![unit_square_vertex_table(&[10.0, 0.0])],
        vec![
            unit_square_vertex_table(&[0.0]),
            unit_square_vertex_table(&[10.0]),
        ],
    ] {
        let both = decode(&tables);
        assert_eq!(both.ir().geometry.bodies.len(), 2);
        assert_eq!(heights(&both), [0.0, 10.0]);
        assert!(!charged(&both, tie) && !charged(&both, unread));
    }
    let partial = decode(&[
        unit_square_vertex_table(&[0.0]),
        unit_square_vertex_table(&[5.0]),
    ]);
    assert_eq!(heights(&partial), [0.0]);
    assert!(charged(&partial, unread));
    for tables in [Vec::new(), vec![unit_square_vertex_table(&[0.0, 5.0])]] {
        let last = decode(&tables);
        assert_eq!(heights(&last), [10.0]);
        assert!(charged(&last, tie));
    }
}

#[test]
fn rosters_whose_loops_start_elsewhere_store_one_result() {
    let source = e5_two_plane_bodies_stream();
    let plane = record_payload(&source, 50);
    let stream = rewritten_stream(&source, |class, id, payload| match id {
        51 => Some((class, plane.clone())),
        94 => {
            let mut turned = payload.to_vec();
            turned[1..9].rotate_left(2);
            Some((class, turned))
        }
        _ => None,
    });
    let result = decode_part(object_main_catpart(&stream));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        charges(&result, crate::loss::CatiaLossCode::TopologyE5StageTie),
        0
    );
}

/// The payload of the record `id`.
fn record_payload(stream: &[u8], id: u32) -> Vec<u8> {
    crate::container::all_e5_record_spans(stream)
        .map(|span| &stream[span])
        .find(|record| record[9..13] == id.to_le_bytes())
        .expect("record of the fixture")[13..]
        .to_vec()
}

/// One root of two unit-square faces on the same four edges. `head` is the
/// `H_root` word; a body record names the root when it is `1`.
pub(super) fn two_sided_square_stream(
    head: i16,
    rewrite: impl Fn(u32) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let source = e5_two_plane_bodies_stream();
    let plane = record_payload(&source, 50);
    let mut stream = rewritten_stream(&source, |class, id, payload| {
        if let Some(payload) = rewrite(id) {
            return Some((class, payload));
        }
        match id {
            51 => Some((class, plane.clone())),
            93 | 97 => Some((0x02, payload.to_vec())),
            94 => {
                let mut shared = payload.to_vec();
                for (member, edge) in (0xd0..0xd4).enumerate() {
                    shared[2 + 2 * member] = edge;
                }
                Some((class, shared))
            }
            _ => None,
        }
    });
    let mut root = vec![0x82, 0xdb, 0xdf, 0x82];
    for sign in [head, 1, -1, -1] {
        root.extend_from_slice(&sign.to_le_bytes());
    }
    append_e5_record(&mut stream, 0x08, 98, &root);
    if head == 1 {
        append_e5_record(&mut stream, 0x01, 99, &[0x81, 0xe2]);
    }
    stream
}

fn assert_valid(result: &cadmpeg_ir::codec::DecodeResult) {
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn a_closed_skin_is_a_sheet_with_the_stored_senses() {
    use cadmpeg_ir::topology::{BodyKind, Sense};
    for (head, kind) in [(1, BodyKind::Solid), (3, BodyKind::Sheet)] {
        let stream = two_sided_square_stream(head, |_| None);
        let result = decode_part(object_main_catpart(&stream));
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.bodies.len(), 1);
        assert_eq!(geometry.bodies[0].kind, kind);
        assert_eq!(geometry.edges.len(), 4);
        assert_eq!(geometry.coedges.len(), 8);
        let senses: Vec<_> = geometry.faces.iter().map(|face| face.sense).collect();
        assert_eq!(senses, [Sense::Reversed, Sense::Forward]);
        assert_valid(&result);
    }
}

#[test]
fn a_face_whose_carrier_has_no_reading_keeps_its_boundary() {
    let stream = two_sided_square_stream(1, |id| (id == 51).then(|| vec![0]));
    let result = decode_part(object_main_catpart(&stream));
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 2);
    assert_eq!(geometry.edges.len(), 4);
    assert_eq!(geometry.vertices.len(), 4);
    assert_eq!(geometry.coedges.len(), 8);
    assert_eq!(
        loss_counts(
            &result,
            crate::loss::CatiaLossCode::GeometryE5FaceCarrierUnread
        ),
        [Some(1)]
    );
    assert_eq!(
        charges(&result, crate::loss::CatiaLossCode::TopologyE5FaceUnread),
        0
    );
    assert_valid(&result);
}

#[test]
fn a_result_without_a_readable_surface_keeps_the_other_carriers() {
    let mut stream = two_sided_square_stream(1, |id| matches!(id, 50 | 51).then(|| vec![0]));
    append_e5_record(&mut stream, 0xc9, 120, &e5_circle_stream()[13..113]);
    let result = decode_part(object_main_catpart(&stream));
    let geometry = &result.ir().geometry;
    assert!(geometry.faces.is_empty());
    assert_eq!(
        charges(
            &result,
            crate::loss::CatiaLossCode::GeometryBrepNotTransferred
        ),
        1
    );
    let [curve] = geometry.curves.as_slice() else {
        panic!("the curve of the circle carrier");
    };
    assert!(matches!(
        curve.geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
    ));
    let [surface] = geometry.surfaces.as_slice() else {
        panic!("the surface of the circle carrier");
    };
    assert!(matches!(
        surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    ));
    assert_valid(&result);
}

#[test]
fn a_face_without_a_complete_boundary_leaves_the_other_faces() {
    // A loop without a reading, and a surface without a reading under vertices
    // that no other face places.
    for broken in [94, 51] {
        let stream = two_squares_without_record(broken);
        let result = decode_part(object_main_catpart(&stream));
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.faces.len(), 1);
        assert_eq!(geometry.edges.len(), 4);
        assert_eq!(geometry.vertices.len(), 4);
        assert_eq!(
            loss_counts(&result, crate::loss::CatiaLossCode::TopologyE5FaceUnread),
            [Some(1)]
        );
        assert_valid(&result);
    }
}

/// One result with a face at `z = 0` and a face at `z = 10`, in which the
/// record `broken` has no reading.
fn two_squares_without_record(broken: u32) -> Vec<u8> {
    let mut stream = rewritten_stream(&e5_two_plane_bodies_stream(), |class, id, _| {
        (id == broken).then(|| (class, vec![0]))
    });
    append_e5_record(
        &mut stream,
        0x08,
        98,
        &[0x82, 0xdb, 0xdf, 0x82, 1, 0, 255, 255, 255, 255, 255, 255],
    );
    append_e5_record(&mut stream, 0x01, 99, &[0x81, 0xe2]);
    stream
}

#[test]
fn two_faces_with_one_sense_on_their_shared_edges_transfer_one_of_them() {
    let stream = rewritten_stream(&two_sided_square_stream(1, |_| None), |class, id, root| {
        (id == 98).then(|| {
            let mut equal = root.to_vec();
            equal.copy_within(6..8, 8);
            (class, equal)
        })
    });
    let result = decode_part(object_main_catpart(&stream));
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.edges.len(), 4);
    assert_eq!(geometry.coedges.len(), 4);
    assert_eq!(
        loss_counts(&result, crate::loss::CatiaLossCode::TopologyE5FaceUnread),
        [Some(1)]
    );
    assert_valid(&result);
}

#[test]
fn a_nested_body_replaces_an_e5_result_that_it_covers() {
    use crate::loss::CatiaLossCode::{
        TopologyE5NestedSpineFallback as Fallback, TopologyE5NestedSpineWithheld as Withheld,
    };
    // The nested body is one unit square at `z = 0`.
    let one_surface = two_sided_square_stream(1, |id| (id == 51).then(|| vec![0]));
    for (stream, e5_faces, faces, code) in [
        (two_squares_without_record(94), 1, 1, Fallback),
        (two_squares_without_record(90), 1, 1, Withheld),
        (one_surface, 2, 2, Withheld),
    ] {
        let nested = crate::test_support::test_container::fbb_only_quad_catpart();
        let part = crate::test_support::test_container::with_outer_preamble(nested, &stream);
        let result = decode_part(part);
        assert_eq!(result.ir().geometry.faces.len(), faces);
        let is_e5 = |face: &cadmpeg_ir::topology::Face| face.id.as_str().starts_with("catia:e5:");
        assert_eq!(
            result.ir().geometry.faces.iter().all(is_e5),
            code == Withheld
        );
        for other in [Fallback, Withheld] {
            assert_eq!(charges(&result, other), usize::from(other == code));
        }
        let losses = &result.report().losses;
        let loss = losses
            .iter()
            .find(|loss| loss.code == code.kind())
            .expect("the decision on the nested body");
        assert!(loss.message.contains(&format!("has {e5_faces} face(s)")));
        assert!(loss.message.contains(" 1 face(s)"));
        assert_valid(&result);
    }
}

fn loss_counts(
    result: &cadmpeg_ir::codec::DecodeResult,
    code: crate::loss::CatiaLossCode,
) -> Vec<Option<u64>> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.count)
        .collect()
}

#[test]
fn a_stored_vertex_table_without_result_vertices_is_reported() {
    let unread = crate::loss::CatiaLossCode::TopologyE5ResultUnread;
    let mut one_roster = e5_torus_topology_stream();
    let complete = decode_part(object_main_catpart(&one_roster));
    assert_eq!(charges(&complete, unread), 0);
    one_roster.extend(unit_square_vertex_table(&[5.0]));

    let mut longest_roster = e5_two_plane_bodies_stream();
    append_e5_record(
        &mut longest_roster,
        0x08,
        98,
        &[0x82, 0xdb, 0xdf, 0x82, 1, 0, 255, 255, 255, 255, 255, 255],
    );
    append_e5_record(&mut longest_roster, 0x01, 99, &[0x81, 0xe2]);
    longest_roster.extend(unit_square_vertex_table(&[0.0]));
    longest_roster.extend(unit_square_vertex_table(&[5.0, 6.0, 7.0]));

    for (stream, faces) in [(one_roster, 1), (longest_roster, 2)] {
        let result = decode_part(object_main_catpart(&stream));
        assert_eq!(result.ir().geometry.faces.len(), faces);
        let losses = &result.report().losses;
        let counts: Vec<_> = losses
            .iter()
            .filter(|loss| loss.code == unread.kind())
            .map(|loss| loss.count)
            .collect();
        assert_eq!(counts, [Some(1)]);
    }
}

#[test]
fn a_face_with_a_trailing_byte_reports_its_carrier_reference() {
    const WRAPPER: u32 = 52;
    let code = crate::loss::CatiaLossCode::GeometryE5ReferencedCarrier;
    for tail in [&[][..], &[0], &[1]] {
        let mut stream = rewritten_stream(&e5_two_plane_bodies_stream(), |class, id, _| {
            let mut face = vec![0x82, 0xb4, 0xda, 1, 0];
            face.extend_from_slice(tail);
            ((class, id) == (0x00, 91)).then_some((class, face))
        });
        let mut wrapper = vec![0x85, 0xb2, 0xb3, 0xb3, 0xbc, 0xbd];
        wrapper.extend_from_slice(&[0; 9]);
        append_e5_record(&mut stream, 0xf4, WRAPPER, &wrapper);
        stream.extend(unit_square_vertex_table(&[0.0]));
        let result = decode_part(object_main_catpart(&stream));
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert_eq!(charges(&result, code), 1, "tail {tail:?}");
    }
}

#[test]
fn decode_e5_stream_binds_file_level_vertex_run() {
    let mut stream = e5_torus_topology_stream();
    let vertex_start = stream
        .windows(3)
        .position(|bytes| bytes == [0x05, 0x08, 0x01])
        .expect("E5 vertex run");
    let vertex_bytes = stream
        .drain(vertex_start..vertex_start + 4 * 15)
        .collect::<Vec<_>>();

    stream.extend_from_slice(b"FINJPL  ");
    stream.extend_from_slice(&0x0000_0080u32.to_be_bytes());
    stream.extend_from_slice(&vertex_bytes);
    let file = object_main_catpart(&stream);
    let vertex_file_start = file
        .windows(vertex_bytes.len())
        .position(|bytes| bytes == vertex_bytes)
        .expect("file-level E5 vertex run");

    let record_range = crate::container::e5_record_stream(&file).expect("coherent E5 walk");
    assert!(!record_range.contains(&vertex_file_start));
    assert!(crate::families::e5::records::e5_vertices(&file[record_range], 4).is_empty());
    assert_eq!(crate::families::e5::records::e5_vertices(&file, 4).len(), 4);
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, file.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::E5Stream);

    let result = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("E5 decode");
    assert_eq!(result.ir().geometry.points.len(), 4);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 4);
}

pub(super) fn e5_loop_members(
    pcurves: &[u32],
    edges: &[u32],
    reversed: &[bool],
) -> Vec<crate::families::e5::graph::E5LoopMember> {
    pcurves
        .iter()
        .zip(edges)
        .zip(reversed)
        .map(
            |((&pcurve, &edge_use), &reversed)| crate::families::e5::graph::E5LoopMember {
                pcurve,
                edge_use,
                reversed,
            },
        )
        .collect()
}

/// The torus body with the payload of each record that `rewrite` replaces.
fn rewritten_torus_stream(rewrite: impl Fn(u8, u32, &[u8]) -> Option<(u8, Vec<u8>)>) -> Vec<u8> {
    rewritten_stream(&e5_torus_topology_stream(), rewrite)
}

/// `source` with the payload of each record that `rewrite` replaces.
fn rewritten_stream(
    source: &[u8],
    rewrite: impl Fn(u8, u32, &[u8]) -> Option<(u8, Vec<u8>)>,
) -> Vec<u8> {
    const HEADER: usize = 13;
    let mut stream = Vec::new();
    let mut copied = 0;
    for span in crate::container::all_e5_record_spans(source) {
        let record = &source[span.clone()];
        let id = u32::from_le_bytes(record[9..HEADER].try_into().unwrap());
        if let Some((class, payload)) = rewrite(record[3], id, &record[HEADER..]) {
            stream.extend_from_slice(&source[copied..span.start]);
            append_e5_record(&mut stream, class, id, &payload);
            copied = span.end;
        }
    }
    stream.extend_from_slice(&source[copied..]);
    stream
}

fn decode_part(file: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("E5 decode")
}

fn charges(result: &cadmpeg_ir::codec::DecodeResult, code: crate::loss::CatiaLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

#[test]
fn a_jet_with_a_native_subrange_transfers_the_body_with_a_loss() {
    // The first UV line as a jet on the knots 0 and 2, cut to the range 0 to 1.
    let jet = rewritten_torus_stream(|class, id, line| {
        if (class, id) != (0x96, 60) {
            return None;
        }
        let value = |at: usize| f64::from_le_bytes(line[at..at + 8].try_into().unwrap());
        let (start, step) = ([value(2), value(10)], [value(18), value(26)]);
        let knot = 2.0;
        let mut payload = line[..2].to_vec();
        for word in [5u32, 0, 0, 2, 0, 0, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.extend_from_slice(&le_f64(knot));
        for word in [6u32, 6, 2] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        for (start, step) in start.into_iter().zip(step) {
            payload.extend_from_slice(&le_f64(start));
            payload.extend_from_slice(&le_f64(start + knot * step));
        }
        for step in step {
            payload.extend_from_slice(&le_f64(step));
            payload.extend_from_slice(&le_f64(step));
        }
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&[0; 32]);
        payload.extend_from_slice(&le_f64(0.0));
        payload.extend_from_slice(&le_f64(1.0));
        Some((0xa0, payload))
    });
    let result = decode_part(object_main_catpart(&jet));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let code = crate::loss::CatiaLossCode::GeometryE5JetNativeRange;
    assert_eq!(charges(&result, code), 1);
    let complete = decode_part(object_main_catpart(&e5_torus_topology_stream()));
    assert_eq!(charges(&complete, code), 0);
}

#[test]
fn a_wide_sample_count_transfers_the_body_with_a_loss() {
    const BOUNDARY_SUFFIX: usize = 3 + 16 + 12;
    let stream = rewritten_torus_stream(|class, _, payload| {
        if class != 0xc0 {
            return None;
        }
        let reference = &payload[1..payload.len() - BOUNDARY_SUFFIX];
        let limits = &payload[payload.len() - 28..payload.len() - 12];
        let mut sampled = vec![0x82];
        sampled.extend_from_slice(reference);
        sampled.extend_from_slice(reference);
        sampled.extend_from_slice(&[0x81, 5, 0]);
        sampled.extend_from_slice(limits);
        sampled.extend_from_slice(&le_f64(0.0));
        sampled.extend_from_slice(limits);
        sampled.extend_from_slice(&2u32.to_le_bytes());
        for _ in 0..3 {
            sampled.extend_from_slice(limits);
        }
        sampled.extend_from_slice(&le_f64(0.0));
        sampled.extend_from_slice(&0u32.to_le_bytes());
        Some((0xc0, sampled))
    });
    let result = decode_part(object_main_catpart(&stream));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        charges(
            &result,
            crate::loss::CatiaLossCode::GeometryE5WideSampleCount
        ),
        1
    );
}

#[test]
fn an_emitted_mesh_from_outer_tables_charges_no_unread_table() {
    let table = |points: &[[f32; 3]]| {
        let count = u8::try_from(points.len()).expect("small table");
        let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, count, count, 0, 0, 0, 1];
        for value in points.iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    let corner = 10.0 + std::f32::consts::SQRT_2;
    let mut tables = table(&[
        [12.0, 0.0, 0.0],
        [0.0, corner, std::f32::consts::SQRT_2],
        [0.0, 10.0, 2.0],
        [10.0, 0.0, 2.0],
    ]);
    tables.extend_from_slice(&0.2f32.to_le_bytes());
    tables.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
    tables.extend_from_slice(&[0x01, 0x41, 0x02, 0xff, 6, 0, 0, 0, 0, 1, 2, 0, 2, 3]);
    tables.extend(table(&[[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]));
    let result = decode_part(crate::test_support::test_container::with_outer_preamble(
        object_main_catpart(&e5_torus_topology_stream()),
        &tables,
    ));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(
        charges(
            &result,
            crate::loss::CatiaLossCode::GeometryDisplayMeshTableUnreadable
        ),
        0
    );
}

fn e5_surface_scale(stream: &[u8]) -> [f64; 2] {
    let surfaces = crate::families::e5::records::e5_surfaces(
        stream,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("decode the E5 surfaces");
    let uv = surfaces
        .first()
        .expect("one surface")
        .neutral_uv([1.0, 1.0]);
    [uv.u, uv.v]
}

#[test]
fn e5_offset_carriers_keep_the_chart_of_their_base() {
    let mut cylinder = vec![0x80];
    for value in [
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 0.0, 1.0, 0.0, 1.0, 1.25, 1.0,
    ] {
        cylinder.extend_from_slice(&le_f64(value));
    }
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xc9, 7, &cylinder);
    assert_eq!(e5_surface_scale(&stream), [0.25, 1.0]);

    let mut torus = vec![0x80];
    for value in [
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 12.0, 2.0, 0.0, 1.0, 0.0, 1.0,
        0.0, 1.0, 0.0, 1.0, 8.0, 4.0, 0.0,
    ] {
        torus.extend_from_slice(&le_f64(value));
    }
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xcc, 7, &torus);
    assert_eq!(e5_surface_scale(&stream), [0.125, 0.25]);
}

#[test]
fn e5_d8_offset_result_measures_its_section_from_the_base() {
    let jets = |stream: &[u8]| crate::families::e5::records::e5_rolling_ball_jets(stream).len();
    // The fixture stores section radius 2 and tail radius 2 with sense -1.
    let offset = |distance: f64| {
        let mut payload = vec![0x82, 0xaa, 0x80];
        payload.extend_from_slice(&le_f64(distance));
        payload.extend_from_slice(&6_u16.to_le_bytes());
        payload.extend_from_slice(&[0; 32]);
        let mut stream = e5_d8_rolling_ball_stream();
        append_e5_record(&mut stream, 0xd6, 43, &payload);
        stream
    };
    assert_eq!(jets(&offset(0.0)), 1);
    assert_eq!(jets(&offset(0.5)), 0);
    let mut shifted = offset(0.5);
    // Three tail fields state the radius; the base radius is 1.5.
    let end = e5_d8_rolling_ball_stream().len() - 3;
    for at in [end - 8, end - 28, end - 36] {
        shifted[at..at + 8].copy_from_slice(&le_f64(1.5));
    }
    assert_eq!(jets(&shifted), 1);
}

#[test]
fn e5_d8_section_lies_inside_its_maximal_limits() {
    // The section limits, the radius, the sense, and the maximal limits.
    let end = e5_d8_rolling_ball_stream().len() - 3;
    let assumed = |fields: &[(usize, f64)]| -> Vec<bool> {
        let mut stream = e5_d8_rolling_ball_stream();
        for &(back, value) in fields {
            stream[end - back..end - back + 8].copy_from_slice(&le_f64(value));
        }
        crate::families::e5::records::e5_rolling_ball_jets(&stream)
            .iter()
            .map(|jet| jet.assumed_limits)
            .collect()
    };
    assert_eq!(assumed(&[(16, -1.0), (8, 5.0)]), [true]);
    assert_eq!(assumed(&[(16, -1.0)]), [true]);
    assert_eq!(assumed(&[(44, -0.0)]), [false]);
    assert!(assumed(&[(16, 0.5)]).is_empty());
    assert!(assumed(&[(8, 1.5)]).is_empty());
    assert!(assumed(&[(36, 1.5)]).is_empty());
}

#[test]
fn e5_d8_spine_range_lies_inside_the_knots() {
    let jet = |fields: &[(usize, f64)]| {
        let mut stream = e5_d8_rolling_ball_stream();
        let end = stream.len() - 3;
        for &(back, value) in fields {
            stream[end - back..end - back + 8].copy_from_slice(&le_f64(value));
        }
        crate::families::e5::records::e5_rolling_ball_jets(&stream).pop()
    };
    let full = jet(&[]).expect("full range");
    assert!(!full.assumed_limits);
    let part = jet(&[(60, 3.0), (52, 4.0)]).expect("part of the knots");
    assert!(part.assumed_limits);
    assert_eq!(part.definition(), full.definition());
    for outside in [(60, 1.0), (52, 6.0), (52, 1.0)] {
        assert!(jet(&[outside]).is_none());
    }
}
