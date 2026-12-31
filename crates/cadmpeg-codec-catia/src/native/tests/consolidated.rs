// SPDX-License-Identifier: Apache-2.0
//! Native-namespace tests for consolidated family layouts.

#![allow(clippy::doc_markdown)]
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use cadmpeg_test_support::wire;

use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::native::owner_chart::{CatiaOwnerChartAddress, CatiaOwnerChartBridge};
use crate::test_support::test_a5_bound::{
    a5_native_edge_run_stream, a5_sphere_bound_edge_stream, a5_torus_bound_edge_stream,
};
use crate::test_support::test_a5a8::a5_pcurve_stream;
use crate::test_support::test_b2::{
    b2_adjacent_face_counted_owner_stream, b2_adjacent_face_owner_stream,
    b2_chamfer_contact_stream, b2_chamfer_stream, b2_class60_reference_stream,
    b2_counted_61_stream, b2_cylinder_stream, b2_fixed_owner_boundary_face_node_cycle_stream,
    b2_implicit_axis_cylinder_stream, b2_owner_chart_stream, b2_pcurve_stream,
    b2_plane_carrier_stream, b2_range_origin_cylinder_stream, b2_reference_list_stream,
    b2_resolved_revolution_stream, b2_torus_stream, class61_false_long_stream,
};
use crate::test_support::test_container::{
    grouped_surface_alias_stream, standard_catpart, standard_catpart_with_outer_body,
    surface_alias_stream,
};
use crate::CatiaCodec;

#[test]
fn native_namespace_retains_unbound_consolidated_pcurve_jets() {
    let mut bytes = Vec::new();
    for _ in 0..6 {
        bytes.extend(a5_pcurve_stream());
        bytes.extend(b2_pcurve_stream());
    }
    let native = crate::native::CatiaNative::decode(&bytes);

    assert_eq!(native.consolidated_pcurves.len(), 12);
    assert_eq!(
        native.consolidated_pcurves[0].family,
        crate::native::CatiaConsolidatedFamily::A
    );
    assert_eq!(
        native.consolidated_pcurves[1].family,
        crate::native::CatiaConsolidatedFamily::B
    );
    assert_eq!(native.consolidated_pcurves[0].support_id, 0x1234);
    assert_eq!(
        native.consolidated_pcurves[0].points,
        vec![[0.0, 0.0], [1.0, 1.0]]
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    invalid.consolidated_pcurves[0].degree = 4;
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_counted_class60_references() {
    let native = crate::native::CatiaNative::decode(&b2_class60_reference_stream());
    let [record] = native.consolidated_class60_records.as_slice() else {
        panic!("one counted class-0x60 record")
    };
    assert_eq!(record.frame.pos, 9);
    assert_eq!(record.source_offset, 9);
    assert_eq!(record.references[0].value, 3);
    assert_eq!(
        record.references[0].encoding,
        crate::native::CatiaAllocationReferenceEncoding::BackwardDistance
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    invalid.consolidated_class60_records[0]
        .id
        .push_str("-changed");
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_counted_class61_members_and_refuses_false_long_fixture() {
    let mut stream = b2_counted_61_stream();
    stream.extend_from_slice(&class61_false_long_stream());
    let native = crate::native::CatiaNative::decode(&stream);
    let [counted] = native.consolidated_class61_records.as_slice() else {
        panic!("one complete counted roster; the manufactured long fixture does not close")
    };
    assert_eq!(
        counted
            .members
            .iter()
            .map(|member| member.value)
            .collect::<Vec<_>>(),
        [1300, 1294, 30, 74]
    );
    assert_eq!(
        &counted.frame.payload[counted.frame.payload.len() - 2..],
        &[0x41, 0x03]
    );
    assert_eq!(counted.roster_control, 1);
    assert_eq!(
        counted
            .members
            .iter()
            .map(|member| member.orientation_bit)
            .collect::<Vec<_>>(),
        [false, false, true, false]
    );
    crate::test_support::assert_native_round_trip(&native);
    let mut invalid = native;
    invalid.consolidated_class61_records[0].members[0].orientation_bit = true;
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn parameter_operand_native_round_trip_preserves_all_compact_widths() {
    let native = crate::native::CatiaNative::decode(
        &crate::test_support::test_b2::b2_compact_parameter_operand_stream(),
    );
    assert_eq!(
        native
            .consolidated_parameter_points
            .iter()
            .map(|p| p.operand.value())
            .collect::<Vec<_>>(),
        [220, 65_390, 1_727_824, u32::MAX, 1]
    );
    crate::test_support::assert_native_round_trip(&native);
}

#[test]
fn native_namespace_retains_all_consolidated_plane_carrier_layouts() {
    let plane_stream = b2_plane_carrier_stream();
    let native = crate::native::CatiaNative::decode(&plane_stream);
    let [direction2, direction3, tail] = native.consolidated_plane_carriers.as_slice() else {
        panic!("three consolidated plane carriers")
    };
    assert_eq!(
        [
            direction2.payload.selector(),
            direction3.payload.selector(),
            tail.payload.selector()
        ],
        [0xe4, 0xc4, 0xec]
    );
    for (carrier, u_bounds) in [
        (direction2, [0.0, 5.0]),
        (direction3, [0.0, 5.0]),
        (tail, [-2.0, 5.0]),
    ] {
        assert!(
            matches!(&carrier.payload, crate::families::b2::records::B2PlaneCarrierPayload::Plane {
            point, direction, u_range, v_range, ..
        } if *point == [10.0,20.0] && direction.get() == [1.0,0.0,0.0]
            && u_range.endpoints() == u_bounds && v_range.endpoints() == [-2.0,3.0])
        );
    }

    crate::test_support::assert_native_round_trip(&native);

    let file = standard_catpart_with_outer_body(plane_stream);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode CATIA plane carrier coverage");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_PLANE_CARRIER_COUNT.as_str()
        ),
        3
    );
}

#[test]
fn native_namespace_retains_consolidated_reference_lists() {
    let native = crate::native::CatiaNative::decode(&b2_reference_list_stream());
    let [list] = native.consolidated_reference_lists.as_slice() else {
        panic!("one consolidated reference list")
    };
    assert_eq!(list.references, (0u32..26).collect::<Vec<_>>());

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    invalid.consolidated_reference_lists[0].references.clear();
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_all_consolidated_cylinder_layouts() {
    let mut stream = b2_cylinder_stream();
    stream.extend_from_slice(&b2_implicit_axis_cylinder_stream());
    stream.extend_from_slice(&b2_range_origin_cylinder_stream());
    let native = crate::native::CatiaNative::decode(&stream);
    let [explicit, implicit, range_origin] = native.consolidated_cylinders.as_slice() else {
        panic!("three consolidated cylinders")
    };
    for (cylinder, frame, radius) in [
        (explicit, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 2.0),
        (implicit, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 2.0),
        (range_origin, [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]], 4.0),
    ] {
        let surface = cylinder.surface;
        assert_eq!(
            [surface.frame().axis(), surface.frame().reference()]
                .map(|axis| <[f64; 3]>::from(*axis.as_raw())),
            frame
        );
        assert_eq!(surface.radius().get(), radius);
        assert_eq!(cylinder.angular_factor, 1.0);
    }
    assert_eq!(
        explicit.surface.origin().get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(range_origin.u_range.endpoints(), [0.0, 8.0]);

    crate::test_support::assert_native_round_trip(&native);
}

#[test]
fn native_namespace_retains_two_support_chamfers() {
    let native = crate::native::CatiaNative::decode(&b2_chamfer_contact_stream());
    let [face] = native.consolidated_chamfers.as_slice() else {
        panic!("one compact chamfer")
    };
    assert_eq!(
        face.support_surfaces
            .map(crate::wire::compact_unsigned::CompactUnsigned::value),
        [1407, 788]
    );
    assert_eq!(
        face.support_pcurves
            .map(crate::wire::compact_unsigned::CompactUnsigned::value),
        [57, 55]
    );
    assert_eq!(
        face.parameters.result_kind,
        crate::families::chamfer::ChamferResultKind::Cone
    );
    assert!(
        matches!(face.parameters.definition, crate::families::chamfer::ChamferDefinition::LengthAngle { length1, .. } if length1.get() == 1.5)
    );
    assert_eq!(
        face.parameter_points,
        [
            "catia:consolidated:parameter-point#0000000226",
            "catia:consolidated:parameter-point#0000000257",
            "catia:consolidated:parameter-point#0000000288",
            "catia:consolidated:parameter-point#0000000319",
        ]
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native.clone();
    invalid.consolidated_chamfers[0].byte_len += 1;
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut invalid = native.clone();
    invalid.consolidated_chamfers[0].parameter_points.swap(0, 1);
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut mixed = b2_chamfer_contact_stream();
    mixed.extend_from_slice(&[0xb2, 0x03, 0x18, 0x02, 0x05, 0x99, 0x99]);
    let mixed = crate::native::CatiaNative::decode(&mixed);
    assert_eq!(mixed.consolidated_chamfers[0].parameter_points.len(), 4);

    let file = standard_catpart_with_outer_body(b2_chamfer_contact_stream());
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode CATIA chamfer");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_CHAMFER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_CHAMFER_PARAMETER_POINT_COUNT.as_str()
        ),
        4
    );
}

#[test]
fn native_namespace_retains_resolved_consolidated_revolution_carriers() {
    let native = crate::native::CatiaNative::decode(&b2_resolved_revolution_stream());
    let [revolution] = native.consolidated_revolutions.as_slice() else {
        panic!("one consolidated revolution carrier")
    };
    assert_eq!(
        revolution.reference_token,
        crate::families::b2::records::CatiaRevolutionReferenceToken::Lead0a
    );
    assert_eq!(revolution.profile_reference, 0x1234);
    assert_eq!(
        revolution.origin,
        crate::test_support::test_b5::finite_vector([1.0, 2.0, 3.0])
    );
    assert_eq!(revolution.direction_x.get(), [1.0, 0.0, 0.0]);
    assert_eq!(revolution.direction_y.get(), [0.0, 1.0, 0.0]);
    assert_eq!(revolution.axis.get(), [0.0, 0.0, 1.0]);
    assert_eq!(revolution.profile_range.endpoints(), [-4.0, 9.0]);
    assert_eq!(
        revolution.profile_circle.as_deref(),
        Some("catia:consolidated:circle#0000000000")
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native.clone();
    invalid.consolidated_revolutions[0].profile_circle = None;
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut invalid = native;
    invalid.consolidated_revolutions[0].axis =
        crate::checked::ExactUnitVector3::new([0.0, 0.0, -1.0]).expect("unit axis");
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(
        &mut file,
        b2_resolved_revolution_stream(),
    );
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode resolved CATIA revolution");
    let directrix = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| {
            curve
                .id
                .as_str()
                .starts_with("catia:consolidated:surface-revolution-directrix#")
        })
        .expect("transferred revolution directrix");
    assert!(
        matches!(directrix.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                if {
                    let center = circle_curve.center().get();
        let axis = circle_curve.frame().axis().as_raw();
        let ref_direction = circle_curve.frame().reference().as_raw();
                    (circle_curve.radius().get() == 3.0)
                        && (center == cadmpeg_ir::math::Point3::new(1.0, 4.0, -2.0)
                            && *axis == cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
                            && *ref_direction == cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0))
                })
    );
    let revolution = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            surface
                .id
                .as_str()
                .starts_with("catia:consolidated:surface-revolution#")
        })
        .expect("transferred revolution construction");
    assert!(decoded.ir().geometry.surfaces.iter().any(|surface| {
        decoded.ir().geometry.procedural_surface_owner(&revolution.id) == Some(&surface.id)
            && surface.source_object.is_none()
            && matches!(surface.geometry.solved_cache(), Some(SolvedSurfaceGeometry::Torus(torus_surface))
                    if {
                        let center = torus_surface.center();
                        let axis = torus_surface.frame().axis().as_raw();
                        let ref_direction = torus_surface.frame().reference().as_raw();
                        (torus_surface.major_radius().get() == 2.0)
                            && (torus_surface.minor_radius().get() == 3.0)
                            && (*center == cadmpeg_ir::math::Point3::new(1.0, 2.0, -2.0)
                                && *axis == cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
                                && *ref_direction == cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0))
                    })
    }));
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
    assert!(match revolution.definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
            matched_payload,
        ) => matches!(
            (
                matched_payload.angular_interval().endpoints(),
                &matched_payload.parameter_interval().map(
                    cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints
                ),
            ),
            (angular_interval, Some([-4.0, 9.0]),)
                if angular_interval == [0.5, 0.5 + std::f64::consts::TAU]
        ),
        _ => false,
    });
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_CONSOLIDATED_REVOLUTION_COUNT.as_str()
        ),
        1
    );
    assert!(!decoded.report().losses.iter().any(|loss| loss
        .message
        .contains("consolidated surface-of-revolution record")));
}

#[test]
fn consolidated_cylinder_frames_round_trip_at_the_stored_pair_tolerance_edge() {
    let component = 1.0_f64 + 6.0e-10;
    let mut stream = b2_cylinder_stream();
    stream[30..38].copy_from_slice(&component.to_le_bytes());
    stream[38..46].copy_from_slice(&0.0_f64.to_le_bytes());
    let native = crate::native::CatiaNative::decode(&stream);
    let [cylinder] = native.consolidated_cylinders.as_slice() else {
        panic!("one consolidated cylinder at the tolerance edge")
    };
    assert_eq!(cylinder.surface.frame().reference().as_raw().y, component);

    let wire = json::to_value(cylinder).expect("serialize CATIA cylinder");
    assert_eq!(
        &json::from_value::<crate::native::CatiaConsolidatedCylinder>(wire)
            .expect("a decoded frame deserializes wherever its stored pair was admitted"),
        cylinder
    );

    crate::test_support::assert_native_round_trip(&native);
}

#[test]
fn native_namespace_retains_exact_consolidated_torus_charts() {
    let native = crate::native::CatiaNative::decode(&b2_torus_stream());
    let [torus] = native.consolidated_tori.as_slice() else {
        panic!("one consolidated torus")
    };
    assert_eq!(
        torus.center,
        crate::test_support::test_b5::finite_vector([1.0, 2.0, 3.0])
    );
    assert_eq!(torus.direction_x.get(), [1.0, 0.0, 0.0]);
    assert_eq!(torus.direction_y.get(), [0.0, 1.0, 0.0]);
    assert_eq!(torus.axis.get(), [0.0, 0.0, 1.0]);
    assert_eq!(torus.major_radius.get(), 7.0);
    assert_eq!(torus.minor_radius.get(), 2.0);
    assert_eq!(
        torus.major_angular_range,
        crate::test_support::test_b5::increasing([
            std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2
        ])
    );
    assert_eq!(
        torus.major_angular_domain,
        crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU])
    );
    assert_eq!(
        torus.minor_angular_range,
        crate::test_support::test_b5::increasing([0.0, std::f64::consts::PI])
    );
    assert_eq!(
        torus.minor_angular_domain,
        crate::test_support::test_b5::increasing([
            -std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2
        ])
    );
    assert_eq!(torus.major_scale.get(), 14.0);
    assert_eq!(torus.minor_scale.get(), 4.0);

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    let [lower, upper] = invalid.consolidated_tori[0]
        .major_angular_domain
        .endpoints();
    invalid.consolidated_tori[0].major_angular_domain =
        crate::test_support::test_b5::increasing([lower + 0.25, upper]);
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_consolidated_owner_packet_and_face_node_relation() {
    let native = crate::native::CatiaNative::decode(&b2_adjacent_face_owner_stream());
    let [packet] = native.consolidated_owner_packets.as_slice() else {
        panic!("one consolidated owner packet")
    };
    assert_eq!(packet.source_index, 0);
    assert!(packet.identity_targets().is_empty());
    let crate::native::CatiaOwnerPacketPayload::FixedNine {
        references,
        identity_encodings,
        numeric_tail,
        ..
    } = &packet.payload
    else {
        panic!("fixed-nine owner payload")
    };
    assert_eq!(*references, [1000, 1, 1001, 2, 1002, 3, 1003, 4, 1004]);
    assert_eq!(
        *identity_encodings,
        std::array::from_fn(
            |index| crate::native::CatiaOwnerIdentityEncoding::Allocation(if index % 2 == 0 {
                crate::native::CatiaAllocationReferenceEncoding::TaggedU16
            } else {
                crate::native::CatiaAllocationReferenceEncoding::BackwardDistance
            },)
        )
    );
    assert_eq!(numeric_tail.header(), [0x84, 0x41, 0xbb, 0x05, 0x0d]);
    assert_eq!(numeric_tail.lower(), [-0.0, 4.5]);
    assert_eq!(numeric_tail.upper(), [12.25, 7.0]);
    assert_eq!(
        numeric_tail.bounds(),
        [[-2.0, 1.0], [3.5, 4.0], [5.25, 6.0]]
    );
    let face_node = packet.face_node.as_ref().expect("face-node relation");
    assert_eq!(packet.source_offset - face_node.source_offset, 11);
    assert_eq!(
        face_node.target_encoding,
        crate::native::CatiaFaceNodeTargetEncoding::Compact
    );
    assert_eq!(face_node.target, 1003);
    assert_eq!(face_node.terminal, [0x03, 0x05]);
    assert_eq!(face_node.target + 1, references[8]);

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    invalid.consolidated_owner_packets[0]
        .face_node
        .as_mut()
        .expect("face-node relation")
        .target -= 1;
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_boundary_face_node_for_checked_cycle_prelude() {
    let (bytes, edge_positions, owner_pos, endpoint_records, face_node_pos) =
        b2_fixed_owner_boundary_face_node_cycle_stream();
    let native = crate::native::CatiaNative::decode(&bytes);
    let [packet] = native.consolidated_owner_packets.as_slice() else {
        panic!("one consolidated owner packet")
    };
    assert!(packet.face_node.is_none());
    let cycle = packet
        .boundary_cycle()
        .expect("closed fixed-owner boundary cycle");
    let face_node = cycle
        .face_node
        .as_ref()
        .expect("source-scoped boundary face node");
    assert_eq!(face_node.frame.pos, u64_from_index(face_node_pos));
    assert_eq!(
        packet.source_offset - face_node.source_offset,
        cadmpeg_core::decode::u64_from_index(owner_pos - face_node_pos)
    );
    assert_eq!(face_node.target, 1014);
    assert_eq!(face_node.terminal, [0x27, 0x05]);
    assert_eq!(
        cycle.edges.map(|edge| edge.byte_offset),
        edge_positions.map(u64_from_index)
    );
    assert_eq!(
        cycle.edges.map(|edge| edge.endpoint_records),
        endpoint_records.map(|pair| pair.map(u64_from_index))
    );

    let mut wrong_terminal = bytes.clone();
    wrong_terminal[face_node_pos + 12] = 0x04;
    let native = crate::native::CatiaNative::decode(&wrong_terminal);
    let [packet] = native.consolidated_owner_packets.as_slice() else {
        panic!("one consolidated owner packet")
    };
    assert!(packet
        .boundary_cycle()
        .expect("cycle survives terminal change")
        .face_node
        .is_none());

    let mut wrong_identity = bytes;
    wrong_identity[face_node_pos + 9] = 0xe1;
    let native = crate::native::CatiaNative::decode(&wrong_identity);
    let [packet] = native.consolidated_owner_packets.as_slice() else {
        panic!("one consolidated owner packet")
    };
    assert!(packet
        .boundary_cycle()
        .expect("cycle survives identity change")
        .face_node
        .is_none());
}

#[test]
fn owner_chart_width_coded_supports_select_unique_alias_rows() {
    let mut bytes = b2_owner_chart_stream(0x2b);
    bytes.extend(grouped_surface_alias_stream(0, 100, 0x148));
    bytes.extend(grouped_surface_alias_stream(1, 200, 0x148));
    let mut pcurve_alias = surface_alias_stream();
    pcurve_alias[8..12].copy_from_slice(&101u32.to_le_bytes());
    bytes.extend(pcurve_alias);
    let mut local_collision = surface_alias_stream();
    local_collision[8..12].copy_from_slice(&1u32.to_le_bytes());
    bytes.extend(local_collision);

    let native = crate::native::CatiaNative::decode(&bytes);
    let chart = native.consolidated_owner_packets[0]
        .owner_chart()
        .expect("owner chart");
    let CatiaOwnerChartBridge::SupportedSurface {
        carrier_surface,
        support_surfaces,
        support_pcurves,
        ..
    } = &chart.bridge
    else {
        panic!("supported-surface bridge")
    };
    let surface_alias = native
        .alias_rows
        .iter()
        .find(|alias| alias.tag() == 100)
        .expect("support-surface alias");
    let pcurve_alias = native
        .alias_rows
        .iter()
        .find(|alias| alias.tag() == 101)
        .expect("support-pcurve alias");
    assert_eq!(
        support_surfaces[0]
            .alias()
            .map(|binding| binding.row().to_owned()),
        Some(surface_alias.id.clone())
    );
    assert_eq!(
        support_surfaces[0]
            .alias()
            .and_then(super::super::owner_chart::CatiaOwnerChartAliasBinding::canonical_tag),
        Some(200)
    );
    assert_eq!(
        support_pcurves[0]
            .alias()
            .map(|binding| binding.row().to_owned()),
        Some(pcurve_alias.id.clone())
    );
    assert_eq!(
        support_pcurves[0]
            .alias()
            .and_then(super::super::owner_chart::CatiaOwnerChartAliasBinding::canonical_tag),
        Some(101)
    );
    assert_ne!(
        support_pcurves[1].encoding(),
        crate::native::CatiaAllocationReferenceEncoding::WidthCoded
    );
    assert_eq!(support_pcurves[1].alias(), None);
    assert_eq!(carrier_surface.alias(), None);

    let mut invalid = native;
    let Some(chart) = invalid.consolidated_owner_packets[0].owner_chart_mut() else {
        panic!("owner chart")
    };
    let CatiaOwnerChartBridge::SupportedSurface {
        support_surfaces, ..
    } = &mut chart.bridge
    else {
        panic!("supported-surface bridge")
    };
    if let CatiaOwnerChartAddress::WidthCoded { alias: Some(alias) } =
        &mut support_surfaces[0].address
    {
        *alias = crate::native::CatiaOwnerChartAliasBinding::new(
            cadmpeg_core::text::NonBlankString::new(alias.row().to_owned())
                .expect("alias row is non-empty"),
            Some(100),
        );
    }
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    invalid
        .store(&mut namespace)
        .expect("store invalid support alias");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));
}

#[test]
fn owner_chart_duplicate_alias_tags_remain_unresolved() {
    let mut bytes = b2_owner_chart_stream(0x2b);
    for lead in [1u32, 0x8e] {
        let mut alias = surface_alias_stream();
        alias[..4].copy_from_slice(&lead.to_le_bytes());
        alias[8..12].copy_from_slice(&100u32.to_le_bytes());
        bytes.extend(alias);
    }

    let native = crate::native::CatiaNative::decode(&bytes);
    let chart = native.consolidated_owner_packets[0]
        .owner_chart()
        .expect("owner chart");
    let CatiaOwnerChartBridge::SupportedSurface {
        support_surfaces, ..
    } = &chart.bridge
    else {
        panic!("supported-surface bridge")
    };
    assert_eq!(support_surfaces[0].alias(), None);
}

#[test]
fn native_namespace_retains_count_framed_owner_packet_and_face_node_relation() {
    let native = crate::native::CatiaNative::decode(&b2_adjacent_face_counted_owner_stream());
    let [packet] = native.consolidated_owner_packets.as_slice() else {
        panic!("one consolidated owner packet")
    };
    let crate::native::CatiaOwnerPacketPayload::Counted {
        references,
        reference_encodings,
        tail,
        ..
    } = &packet.payload
    else {
        panic!("count-framed owner payload")
    };
    assert_eq!(references, &[911, 7, 263, 258, 281, 276, 917]);
    assert_eq!(
        reference_encodings,
        &[
            crate::native::CatiaAllocationReferenceEncoding::WidthCoded,
            crate::native::CatiaAllocationReferenceEncoding::BackwardDistance,
            crate::native::CatiaAllocationReferenceEncoding::WidthCoded,
            crate::native::CatiaAllocationReferenceEncoding::WidthCoded,
            crate::native::CatiaAllocationReferenceEncoding::WidthCoded,
            crate::native::CatiaAllocationReferenceEncoding::WidthCoded,
            crate::native::CatiaAllocationReferenceEncoding::WidthCoded,
        ]
    );
    assert_eq!(tail.as_slice(), &[0x83, 0x41, 0x92, 0x00, 0x01]);
    let face_node = packet.face_node.as_ref().expect("face-node relation");
    assert_eq!(face_node.target, 916);
    assert_eq!(
        face_node.target + 1,
        *references.last().expect("final owner reference")
    );

    crate::test_support::assert_native_round_trip(&native);
}

#[test]
fn an_edge_run_with_its_senses_in_the_other_order_is_retained() {
    let mut bytes = a5_native_edge_run_stream(6, 139, 142);
    let identity = crate::test_support::test_a5a8::a5_native_edge_identity_stream(6, 139, 142);
    let at = bytes.len() - identity.len();
    bytes[at + 8] = 0x84;
    bytes[at + 17] = 0x88;
    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(native.consolidated_edge_runs.len(), 1);
}

#[test]
fn native_namespace_retains_consolidated_historical_edge_runs() {
    let bytes = a5_native_edge_run_stream(6, 139, 142);
    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(native.consolidated_pcurves.len(), 2);
    assert_eq!(native.consolidated_edge_runs.len(), 1);
    let run = &native.consolidated_edge_runs[0];
    assert_eq!(
        run.pcurves,
        [
            "catia:consolidated:pcurve#0000000000",
            "catia:consolidated:pcurve#0000000147"
        ]
    );
    let [node] = native.consolidated_edge_nodes.as_slice() else {
        panic!("one consolidated edge node");
    };
    let node_id = crate::native::consolidated_id("edge-node", node.byte_offset);
    assert_eq!(run.node, node_id);
    assert_eq!(node.vertex_refs, [139, 142]);
    assert_eq!(
        native.vertex_identity_ids(node),
        [
            "catia:consolidated:vertex-identity#0",
            "catia:consolidated:vertex-identity#1"
        ]
    );
    assert_eq!(node.parameter_selectors, [2, 1]);
    let uses = node.uses.as_ref().expect("edge-owned oriented uses");
    assert_eq!(uses.references, [[4, 5], [5, 6]]);
    let definition = node.definition.as_ref().expect("edge-owned definition");
    assert_eq!(u8::from(definition.class()), 0x23);
    assert!(definition.frame().pos < node.byte_offset);
    assert_eq!(native.consolidated_vertex_identities.len(), 2);
    assert_eq!(native.consolidated_vertex_identities[0].identity, 139);
    assert_eq!(
        native.consolidated_vertex_identities[0].incident_edge_nodes,
        [node_id]
    );

    let file = standard_catpart_with_outer_body(bytes.clone());
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode consolidated edge-run coverage");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_SUPPORT_BINDING_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_CONSOLIDATED_EDGE_RUN_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::PARTIALLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::FULLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_SHARED_LOCUS_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_ENDPOINT_LOCUS_COUNT.as_str()
        ),
        0
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    invalid.consolidated_edge_runs[0].pcurves[1] = "missing".to_string();
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut invalid = crate::native::CatiaNative::decode(&bytes);
    invalid.consolidated_edge_nodes[0].uses = None;
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut invalid = crate::native::CatiaNative::decode(&bytes);
    invalid.consolidated_vertex_identities[0]
        .incident_edge_nodes
        .clear();
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[track_caller]
fn assert_edge_pair_shares_vertex_identities(
    native: &crate::native::CatiaNative,
    records: [u64; 2],
) {
    assert_eq!(native.consolidated_edge_nodes.len(), 2);
    assert_eq!(native.consolidated_vertex_identities.len(), 2);
    assert_eq!(
        native.consolidated_edge_nodes[0].endpoint_records,
        Some(records)
    );
    assert_eq!(
        native.vertex_identity_ids(&native.consolidated_edge_nodes[0]),
        native.vertex_identity_ids(&native.consolidated_edge_nodes[1])
    );
    assert_eq!(
        native
            .consolidated_vertex_identities
            .iter()
            .map(|identity| identity.endpoint_record)
            .collect::<Vec<_>>(),
        records.map(Some)
    );
}

#[test]
fn compact_vertex_identity_uses_resolved_endpoint_records() {
    let first_edge = [
        0xb2, 0x03, 0x5e, 0x09, 0x05, 0x06, 0x20, 0x03, 0x07, 0x06, 0x30, 0x06, 0x31, 0x21,
    ];
    let vertex = [0xb2, 0x03, 0x5d, 0x02, 0x05, 0x03, 0x00];
    let second_edge = [
        0xb2, 0x03, 0x5e, 0x09, 0x05, 0x06, 0x21, 0x09, 0x0d, 0x06, 0x32, 0x06, 0x33, 0x21,
    ];
    let first_vertex_pos = u64_from_index(first_edge.len());
    let second_vertex_pos = first_vertex_pos + u64_from_index(vertex.len());
    let mut bytes = first_edge.to_vec();
    bytes.extend_from_slice(&vertex);
    bytes.extend_from_slice(&vertex);
    bytes.extend_from_slice(&second_edge);

    let native = crate::native::CatiaNative::decode(&bytes);
    assert_edge_pair_shares_vertex_identities(&native, [first_vertex_pos, second_vertex_pos]);
    assert_eq!(
        native.consolidated_edge_nodes[1].endpoint_records,
        Some([first_vertex_pos, second_vertex_pos])
    );
}

#[test]
fn width_coded_forward_endpoints_merge_by_class18_record_identity() {
    fn edge(start_distance: u8, end_distance: u8) -> Vec<u8> {
        vec![
            0xb2,
            0x03,
            0x5e,
            0x0a,
            0x05,
            0x03,
            0x08,
            start_distance,
            0x00,
            0x08,
            end_distance,
            0x00,
            0x07,
            0x0b,
            0x21,
        ]
    }

    let filler = [0xb2, 0x03, 0x05, 0x01, 0x05, 0x01];
    let endpoint = [0xb2, 0x03, 0x18, 0x01, 0x05, 0x01];
    let mut bytes = edge(4, 5);
    bytes.extend_from_slice(&edge(3, 4));
    bytes.extend_from_slice(&filler);
    bytes.extend_from_slice(&filler);
    let first_endpoint = u64_from_index(bytes.len());
    bytes.extend_from_slice(&endpoint);
    let second_endpoint = u64_from_index(bytes.len());
    bytes.extend_from_slice(&endpoint);

    let native = crate::native::CatiaNative::decode(&bytes);
    assert_edge_pair_shares_vertex_identities(&native, [first_endpoint, second_endpoint]);
}

mod vertex_identity;

mod admission;

#[test]
fn consolidated_tables_are_charged_one_record_at_a_time() {
    let mut stream = a5_native_edge_run_stream(6, 139, 142);
    // One record of each raw class, 0x60 and 0x61.
    stream.extend_from_slice(&[0xb2, 0x03, 0x60, 5, 0x49, 0x84, 0x03, 0x07, 0x0b, 0x0f]);
    stream.extend_from_slice(&[0xb2, 0x03, 0x61, 4, 0x05, 0x81, 0x03, 0x13, 0x03]);
    let (limit, operations, native) = crate::test_support::entity_refusals(&stream);
    assert_eq!(native.consolidated_class60_records.len(), 1);
    assert_eq!(native.consolidated_class61_records.len(), 1);
    let records = [
        native.consolidated_a5_charts.len(),
        native.consolidated_a_class25_maps.len(),
        native.consolidated_chamfers.len(),
        native.consolidated_circles.len(),
        native.consolidated_class5b5c_records.len(),
        native.consolidated_class60_records.len(),
        native.consolidated_class61_records.len(),
        native.consolidated_cones.len(),
        native.consolidated_cylinders.len(),
        native.consolidated_domain_relations.len(),
        native.consolidated_edge_nodes.len(),
        native.consolidated_edge_runs.len(),
        native.consolidated_four_reference_edges.len(),
        native.consolidated_line_profiles.len(),
        native.consolidated_owner_packets.len(),
        native.consolidated_parameter_points.len(),
        native.consolidated_pcurves.len(),
        native.consolidated_plane_carriers.len(),
        native.consolidated_reference_lists.len(),
        native.consolidated_revolutions.len(),
        native.consolidated_rolling_ball_constructions.len(),
        native.consolidated_rolling_ball_continuations.len(),
        native.consolidated_spheres.len(),
        native.consolidated_tori.len(),
        native.consolidated_vertex_identities.len(),
    ];
    assert!(operations.contains(&"admit CATIA consolidated record"));
    assert_eq!(limit, u64_from_index(records.iter().sum()));
}

#[test]
fn an_edge_run_without_typed_side_uses_is_reported() {
    let typed = a5_native_edge_run_stream(6, 139, 142);
    let mut untyped = typed.clone();
    let use_head = [0xb2, 0x03, 0x06, 0x04, 0x05, 0x82];
    let first_use = untyped
        .windows(use_head.len())
        .position(|window| window == use_head)
        .expect("the first side use");
    // The byte after the two references states the sense of the use.
    let sense = first_use + use_head.len() + 2;
    assert_eq!(untyped[sense], 0x88);
    untyped[sense] = 0x8c;
    let reports = |stream: &[u8]| {
        crate::test_support::decode_catpart(
            crate::test_support::test_container::standard_catpart_from_streams(stream, &[]),
        )
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.consolidated-edge-run-unread")
    };
    assert!(!reports(&typed));
    assert!(reports(&untyped));
}

#[test]
fn an_edge_run_whose_pcurve_ranges_differ_is_reported() {
    let agreeing = a5_native_edge_run_stream(6, 139, 142);
    let mut differing = agreeing.clone();
    // The second pcurve states its range as its two knots and again before its
    // closing byte; both change, so that the pcurve itself stays readable.
    let knots: Vec<u8> = [0.0_f64, 1.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect();
    let record_len = crate::test_support::test_a5a8::a5_pcurve_stream_with_support_and_uv(
        0x1234,
        [0.0, 1.0],
        [0.0, 1.0],
    )
    .len();
    for follows in [&[9_u8, 2][..], &[0x07][..]] {
        let pattern = [knots.as_slice(), follows].concat();
        let at = differing[record_len..]
            .windows(pattern.len())
            .position(|window| window == pattern)
            .expect("a range of the second pcurve");
        let upper = record_len + at + 8;
        differing[upper..upper + 8].copy_from_slice(&2.0_f64.to_le_bytes());
    }
    let native = crate::native::CatiaNative::decode(&differing);
    assert_eq!(native.consolidated_pcurves.len(), 2);
    assert!(native.consolidated_edge_runs.is_empty());
    let reports = |stream: &[u8]| {
        crate::test_support::decode_catpart(
            crate::test_support::test_container::standard_catpart_from_streams(stream, &[]),
        )
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.consolidated-edge-run-unread")
    };
    assert!(!reports(&agreeing));
    assert!(reports(&differing));
}
