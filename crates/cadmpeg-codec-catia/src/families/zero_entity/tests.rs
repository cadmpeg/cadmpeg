// SPDX-License-Identifier: Apache-2.0
//! Zero-entity dump tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]
use cadmpeg_test_support::{edit, wire};

use cadmpeg_ir::geometry::SolvedCurveGeometry;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use crate::container::OUTER_MAGIC;
use crate::test_support::test_container::{
    standard_catpart, zero_entity_catpart, zero_entity_cylinder_catpart,
    zero_entity_cylinder_parametric_support_catpart, zero_entity_nurbs_catpart,
};
use crate::test_support::test_zero_entity::{
    zero_entity_face_loop_support_stream, zero_entity_face_support_stream,
    zero_entity_ownership_stream, zero_entity_support_stream, zero_entity_topology_stream,
};
use crate::variant::Variant;
use crate::CatiaCodec;

#[test]
fn decode_zero_entity_falls_back_to_metadata() {
    let f = zero_entity_catpart();
    let scan = crate::test_support::scan_service(f.clone());
    assert_eq!(scan.variant, Variant::ZeroEntity);
    assert!(scan.inner.is_none());

    let mut cur = Cursor::new(f);
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert!(!result.report().geometry_transferred());
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(
        source
            .dialect()
            .expect("classified source")
            .dialect()
            .as_str(),
        "catia:zero-entity"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|l| l.message.contains("catia:zero-entity")));
}

/// Scan `file` and decode the native records of its consolidated ranges.
fn scan_and_decode(
    file: Vec<u8>,
) -> (
    crate::container::ContainerScan<'static>,
    crate::native::CatiaNative,
) {
    let scan = crate::test_support::scan_service(file);
    let ranges = crate::container::consolidated_record_ranges(&scan);
    let native = crate::native::CatiaNative::decode_with_record_ranges(&scan.data, &ranges);
    (scan, native)
}

#[test]
fn zero_entity_directory_markers_stay_outside_the_record_stream() {
    let mut body = vec![0u8; 16];
    body[12..].copy_from_slice(&[0xa9, 0x03, 0x10, 0x08]);
    let directory = [0xa9, 0x03, 0x10, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let file = crate::test_support::test_container::outer_catpart(&body, &directory);

    let (scan, native) = scan_and_decode(file);
    assert_eq!(scan.census.a9_records, 0);
    assert_eq!(scan.variant, Variant::Unknown);
    assert!(native.zero_entity_records.is_empty());
    assert!(native.zero_entity_support_runs.is_empty());
}

#[test]
fn zero_entity_finjpl_records_stay_outside_the_record_stream() {
    let record = [0xa9, 0x03, 0x10, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut body = record.to_vec();
    body.extend_from_slice(b"FINJPL  ");
    body.extend_from_slice(&record);
    let directory = [0u8; 16];
    let file = crate::test_support::test_container::outer_catpart(&body, &directory);

    let (scan, native) = scan_and_decode(file);
    assert_eq!(scan.census.a9_records, 1);
    assert_eq!(scan.variant, Variant::ZeroEntity);
    assert_eq!(native.zero_entity_records.len(), 1);
}

#[test]
fn decode_zero_entity_transfers_framed_cylinder() {
    let mut cur = Cursor::new(zero_entity_cylinder_catpart());
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert!(result.ir().geometry.points.is_empty());
    assert!(result.ir().geometry.vertices.is_empty());
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(result.ir().geometry.shells.is_empty());
    match &result.ir().geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();
            assert_eq!(*origin, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
            assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
            assert_eq!(
                *ref_direction,
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
            );
            assert_eq!(radius, 4.0);
        }
        other => panic!("expected cylinder, got {other:?}"),
    }
    crate::test_support::assert_neutral_valid(result.ir());
}

#[test]
fn zero_entity_surface_entity_limit_refuses_before_surface_push() {
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 1;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let error = CatiaCodec
        .decode(&mut Cursor::new(zero_entity_cylinder_catpart()), &options)
        .expect_err("one raw payload and one surface exceed one entity");
    assert!(matches!(error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA family model entity"));
}

#[test]
fn decode_zero_entity_transfers_parametric_surface_curve_without_a_cache() {
    let result = CatiaCodec
        .decode(
            &mut Cursor::new(zero_entity_cylinder_parametric_support_catpart()),
            &DecodeOptions::default(),
        )
        .expect("decode zero-entity parametric support");

    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_ZERO_ENTITY_SUPPORT_CURVE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_ZERO_ENTITY_PARAMETRIC_SURFACE_CURVE_COUNT.as_str()
        ),
        1
    );
    let [curve] = result.ir().geometry.curves.as_slice() else {
        panic!("one transferred support curve")
    };
    let [construction] = result.ir().geometry.procedural_curves.as_slice() else {
        panic!("one cacheless support construction")
    };
    assert!(matches!(
        &curve.geometry,
        cadmpeg_ir::geometry::CurveGeometry::Procedural {
            construction: id,
            ..
        } if id == &construction.id
    ));
    assert_eq!(
        result
            .ir()
            .geometry
            .procedural_curve_owner(&construction.id),
        Some(&curve.id)
    );
    assert_eq!(construction.cache_fit_tolerance(), None);
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
        family:
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
        ..
    } = construction.definition()
    else {
        panic!("parametric surface-curve construction")
    };
    assert_eq!(context.parameter_range().endpoints(), [0.0, 1.0]);
    assert_eq!(
        context.sides()[0].surface.as_ref(),
        Some(&result.ir().geometry.surfaces[0].id)
    );
    assert!(context.sides()[0].pcurve.is_some());
    assert_eq!(context.sides()[1].surface, None);
    assert_eq!(context.sides()[1].pcurve, None);

    crate::test_support::assert_neutral_valid(result.ir());
}

#[test]
fn decode_zero_entity_transfers_exact_model_curve_directly() {
    let mut file = vec![0u8; 16];
    file[..8].copy_from_slice(OUTER_MAGIC);
    file.extend(zero_entity_support_stream());
    let result = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode zero-entity exact support");

    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_ZERO_ENTITY_SUPPORT_CURVE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_ZERO_ENTITY_PARAMETRIC_SURFACE_CURVE_COUNT.as_str()
        ),
        0
    );
    assert!(matches!(
        result.ir().geometry.curves.as_slice(),
        [cadmpeg_ir::geometry::Curve {
            geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)),
            ..
        }]
    ));
    assert!(result.ir().geometry.procedural_curves.is_empty());

    crate::test_support::assert_neutral_valid(result.ir());
}

#[test]
fn decode_zero_entity_transfers_inline_nurbs_surface() {
    let mut cur = Cursor::new(zero_entity_nurbs_catpart());
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    match &result.ir().geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) => {
            assert_eq!((surface.u_degree(), surface.v_degree()), (3, 3));
            assert_eq!((surface.u_count(), surface.v_count()), (7, 7));
            assert_eq!(
                surface.u_knots().as_slice(),
                [0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0]
            );
            assert_eq!(surface.poles().len(), 49);
            assert_eq!(surface.poles().into_iter().nth(48).unwrap().x, 48.0);
        }
        other => panic!("expected NURBS surface, got {other:?}"),
    }
}

#[test]
fn native_namespace_retains_zero_entity_surface_support_runs() {
    let mut stream = zero_entity_face_loop_support_stream();
    let support_slot = 0x6a + 12 + 13;
    stream[support_slot..support_slot + 4].copy_from_slice(&1u32.to_le_bytes());
    let native = crate::native::CatiaNative::decode(&stream);
    let [run] = native.zero_entity_support_runs.as_slice() else {
        panic!("one zero-entity support run")
    };
    assert_eq!(run.carrier_byte_offset, 0);
    assert_eq!(run.carrier_record_ordinal, 1);
    let face = run.face.as_ref().expect("positionally aligned face");
    assert_eq!(face.record_ordinal, 3);
    assert_eq!(face.allocations, [10, 3]);
    assert_eq!(face.loop_terminals, [7]);
    let [loop_record] = face.loops.as_slice() else {
        panic!("one loop")
    };
    assert_eq!(loop_record.member_ids, [6]);
    assert_eq!(loop_record.edge_stride_distances, [1]);
    assert!(loop_record.edge_stride_records.is_empty());
    assert_eq!(loop_record.terminal_id, 7);
    assert_eq!(loop_record.loop_class, 0x41);
    assert_eq!(loop_record.forward_senses, [true]);
    assert_eq!(loop_record.support_record_ordinals, [2]);
    assert!(loop_record.oriented_model_endpoints.is_empty());
    let [support] = run.supports.as_slice() else {
        panic!("one zero-entity support occurrence")
    };
    assert_eq!(support.tag, [0x21, 0x71]);
    assert_eq!(support.record_ordinal, 2);
    assert_eq!(support.face_local_slot, 1);
    assert_eq!(
        support.uv_endpoints,
        Some([[-2.0, 4.0], [6.0, 8.0]].map(crate::test_support::test_b5::finite_pair))
    );
    assert!(matches!(
        support.pcurve,
        Some(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { ref nurbs })
            if nurbs.degree() == 1
                && nurbs.control_points().len() == 2
                && nurbs.weights().is_none()
                && !nurbs.periodic()
    ));
    assert!(matches!(
        support.model_curve,
        Some(cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref nurbs)))
            if nurbs.degree() == 1
                && nurbs.control_points().len() == 2
                && nurbs.weights().is_none()
                && !nurbs.periodic()
    ));
    assert!(support.model_curve_construction.is_none());
    assert_eq!(
        support.model_parameters,
        Some(crate::test_support::test_b5::finite_pair([0.0, 1.0]))
    );
    assert_eq!(
        support.model_midpoint,
        Some(crate::test_support::test_b5::point([3.0, 8.0, 3.0]))
    );
    assert_eq!(
        support.model_endpoints,
        Some(crate::test_support::test_b5::points([
            [-1.0, 6.0, 3.0],
            [7.0, 10.0, 3.0]
        ]))
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid_face = native.clone();
    invalid_face.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loop_terminals[0] = 8;
    crate::test_support::assert_native_load_refuses(&invalid_face);

    let mut zero_face_terminal = native.clone();
    zero_face_terminal.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loop_terminals[0] = 0;
    crate::test_support::assert_native_load_refuses(&zero_face_terminal);

    let mut invalid_loop_roster = native.clone();
    invalid_loop_roster.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loops[0]
        .loop_class = 0x50;
    crate::test_support::assert_native_load_refuses(&invalid_loop_roster);

    let mut invalid_face_allocation = native.clone();
    invalid_face_allocation.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .allocations[0] = 0;
    crate::test_support::assert_native_load_refuses(&invalid_face_allocation);

    let mut invalid_face_control = native.clone();
    invalid_face_control.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .terminal_control = 0x04;
    crate::test_support::assert_native_load_refuses(&invalid_face_control);

    let mut invalid_loop_gap = native.clone();
    invalid_loop_gap.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loops[0]
        .gap = 0;
    crate::test_support::assert_native_load_refuses(&invalid_loop_gap);

    let mut invalid_support_slot = native.clone();
    invalid_support_slot.zero_entity_support_runs[0].supports[0].face_local_slot = 0;
    crate::test_support::assert_native_load_refuses(&invalid_support_slot);

    let mut invalid_loop = native.clone();
    invalid_loop.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loops[0]
        .forward_senses
        .clear();
    crate::test_support::assert_native_load_refuses(&invalid_loop);

    let mut invalid_typed_record = native.clone();
    invalid_typed_record.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loops[0]
        .edge_stride_records
        .push("catia:zero-entity:record#2".to_string());
    crate::test_support::assert_native_load_refuses(&invalid_typed_record);

    let mut invalid_binding = native.clone();
    invalid_binding.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loops[0]
        .support_record_ordinals[0] = 1;
    crate::test_support::assert_native_load_refuses(&invalid_binding);

    let mut invalid_model_curve = native.clone();
    let Some(cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(model_curve))) =
        invalid_model_curve.zero_entity_support_runs[0].supports[0]
            .model_curve
            .as_mut()
    else {
        panic!("NURBS support model curve")
    };
    {
        let replacement = true;
        edit::replace(model_curve, |previous| {
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                previous.degree(),
                previous.knots().to_vec(),
                previous.pole_rows().clone(),
                replacement,
            )
        })
        .unwrap();
    };
    crate::test_support::assert_native_load_refuses(&invalid_model_curve);

    let mut invalid_model_parameters = native.clone();
    invalid_model_parameters.zero_entity_support_runs[0].supports[0].model_parameters =
        Some(crate::test_support::test_b5::finite_pair([1.0, 1.0]));
    crate::test_support::assert_native_load_refuses(&invalid_model_parameters);

    let mut missing_model_midpoint = native.clone();
    missing_model_midpoint.zero_entity_support_runs[0].supports[0].model_midpoint = None;
    crate::test_support::assert_native_load_refuses(&missing_model_midpoint);

    let mut invalid_model_construction = native.clone();
    invalid_model_construction.zero_entity_support_runs[0].supports[0].model_curve_construction =
        Some(
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(
                cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                    [0.0, 1.0],
                    cadmpeg_ir::geometry::helix::HelixFrame {
                        center: cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        major: cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                        minor: cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                        pitch: cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        axis: cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    },
                    1.0,
                    None,
                )
                .unwrap(),
            ),
        );
    crate::test_support::assert_native_load_refuses(&invalid_model_construction);

    let mut invalid_oriented_endpoints = native.clone();
    invalid_oriented_endpoints.zero_entity_support_runs[0]
        .face
        .as_mut()
        .expect("face")
        .loops[0]
        .oriented_model_endpoints
        .push(crate::test_support::test_b5::points([
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ]));
    crate::test_support::assert_native_load_refuses(&invalid_oriented_endpoints);

    // A support model endpoint holds an admitted point, so a non-finite
    // coordinate is refused before a native record can hold it.
    assert!(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(f64::NAN, 6.0, 3.0))
            .is_none()
    );

    let mut invalid = native;
    invalid.zero_entity_support_runs[0].supports[0].uv_endpoints = None;
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_closed_zero_entity_endpoint_tapes() {
    let mut stream = zero_entity_face_loop_support_stream();
    let support = 0x6a + 12;
    stream[support + 13..support + 17].copy_from_slice(&1u32.to_le_bytes());
    let first_endpoint: [u8; 16] = stream[support + 93..support + 109]
        .try_into()
        .expect("endpoint pair");
    stream[support + 109..support + 125].copy_from_slice(&first_endpoint);

    let native = crate::native::CatiaNative::decode(&stream);
    let loop_record = &native.zero_entity_support_runs[0]
        .face
        .as_ref()
        .expect("face")
        .loops[0];
    assert_eq!(
        loop_record.oriented_model_endpoints,
        [[
            cadmpeg_ir::math::Point3::new(-1.0, 6.0, 3.0),
            cadmpeg_ir::math::Point3::new(-1.0, 6.0, 3.0),
        ]]
    );

    crate::test_support::assert_native_round_trip(&native);
}

#[test]
fn native_namespace_retains_zero_entity_ownership_root() {
    let mut stream = zero_entity_face_support_stream();
    stream.extend(zero_entity_ownership_stream(1));
    let native = crate::native::CatiaNative::decode(&stream);
    let [root] = native.zero_entity_ownership_roots.as_slice() else {
        panic!("one zero-entity ownership root")
    };
    assert_eq!(root.face_slots, [1]);
    assert_eq!(root.face_roster_record_ordinal, 4);
    assert_eq!(root.shell_record_ordinal, 5);
    assert_eq!(root.body_record_ordinal, 6);
    assert_eq!(
        native.zero_entity_records[3].logical_end,
        root.shell_byte_offset
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native;
    invalid.zero_entity_ownership_roots[0].face_slots.clear();
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn native_namespace_retains_multiple_zero_entity_ownership_candidates() {
    let mut stream = zero_entity_face_support_stream();
    stream.extend(zero_entity_ownership_stream(1));
    stream.extend(zero_entity_ownership_stream(1));

    let native = crate::native::CatiaNative::decode(&stream);
    assert_eq!(native.zero_entity_ownership_roots.len(), 2);
    assert_eq!(
        native.zero_entity_ownership_roots[0].id,
        "catia:zero-entity:ownership-root#0"
    );
    assert_eq!(
        native.zero_entity_ownership_roots[1].id,
        "catia:zero-entity:ownership-root#1"
    );
    assert_eq!(
        native.zero_entity_ownership_roots[0].face_roster_record_ordinal,
        4
    );
    assert_eq!(
        native.zero_entity_ownership_roots[1].face_roster_record_ordinal,
        7
    );

    crate::test_support::assert_native_round_trip(&native);
}

#[test]
fn native_namespace_retains_separate_zero_entity_topology_registries() {
    let native = crate::native::CatiaNative::decode(&zero_entity_topology_stream());
    assert_eq!(native.zero_entity_records.len(), 8);
    assert_eq!(native.zero_entity_records[0].record_ordinal, 1);
    assert_eq!(native.zero_entity_records[0].tag, [0x5e, 0x1a]);
    let [edge_stride] = native.zero_entity_edge_strides.as_slice() else {
        panic!("one zero-entity edge stride")
    };
    assert_eq!(edge_stride.record_ordinal, 1);
    assert_eq!(edge_stride.allocations, [5, 7, 8, 4, 3]);

    let [pair] = native.zero_entity_oriented_use_pairs.as_slice() else {
        panic!("one zero-entity oriented-use pair")
    };
    assert_eq!(pair.header_record_ordinal, 2);
    assert_eq!(pair.base_columns, [100, 200]);

    let [incidence] = native.zero_entity_vertex_incidences.as_slice() else {
        panic!("one zero-entity vertex incidence")
    };
    assert_eq!(incidence.record_ordinal, 5);
    assert_eq!(incidence.allocations, [1, 2, 5]);
    assert_eq!(
        incidence.vertex_record.as_deref(),
        Some("catia:zero-entity:record#6")
    );

    crate::test_support::assert_native_round_trip(&native);

    let mut invalid = native.clone();
    invalid.zero_entity_edge_strides[0].allocations[0] = 0;
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut invalid = native.clone();
    invalid.zero_entity_vertex_incidences[0].vertex_record = None;
    crate::test_support::assert_native_load_refuses(&invalid);

    let mut invalid = native;
    invalid.zero_entity_oriented_use_pairs[0].uses[1].allocations[0] += 1;
    crate::test_support::assert_native_load_refuses(&invalid);
}

#[test]
fn zero_entity_vertex_binding_declines_atomically_when_structure_changes() {
    let bytes = zero_entity_topology_stream();
    let native = crate::native::CatiaNative::decode(&bytes);
    let vertex_offset =
        usize::try_from(native.zero_entity_records[5].byte_offset).expect("fixture byte offset");

    let mut missing_vertex = bytes;
    missing_vertex[vertex_offset + 2] = 0x60;
    let missing_vertex = crate::native::CatiaNative::decode(&missing_vertex);
    assert!(missing_vertex.zero_entity_vertex_incidences.is_empty());

    let mut separated_vertex = zero_entity_topology_stream();
    separated_vertex.insert(vertex_offset, 0xff);
    let separated_vertex = crate::native::CatiaNative::decode(&separated_vertex);
    assert!(separated_vertex.zero_entity_vertex_incidences.is_empty());
}

#[test]
fn decode_reports_zero_entity_surface_support_runs() {
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(
        &mut file,
        zero_entity_face_loop_support_stream(),
    );
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode zero-entity support run");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_FACE_BOUND_SUPPORT_RUN_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_03_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_05_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_TERMINAL_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_RECORD_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_CLASS_41_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_CLASS_50_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_CLASS_C1_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_FORWARD_LOOP_MEMBER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_REVERSED_LOOP_MEMBER_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_LOOP_MEMBER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_RUN_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_OCCURRENCE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_PCURVE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_MODEL_CURVE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_MODEL_CONSTRUCTION_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_UV_ENDPOINT_PAIR_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_MODEL_MIDPOINT_COUNT.as_str()
        ),
        1
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Topology
            && loss
                .message
                .contains("1 zero-entity surface-support run(s)")
            && loss
                .message
                .contains("1 run(s) bind the complete face roster")
            && loss.message.contains("1 stored member sense(s)")
            && loss.message.contains("oriented-use")
    }));
}

#[test]
fn decode_reports_separate_zero_entity_topology_registries() {
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(
        &mut file,
        zero_entity_topology_stream(),
    );
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode zero-entity topology registries");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_RECORD_COUNT.as_str()
        ),
        8
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_ALLOCATION_COUNT.as_str()
        ),
        5
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_TOPOLOGY_DISTANCE_COUNT.as_str()
        ),
        3
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_VERTEX_OWNER_DISTANCE_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_USE_PAIR_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_USE_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_USE_ALLOCATION_COUNT.as_str()
        ),
        4
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_ALLOCATION_COUNT.as_str()
        ),
        3
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_ZERO_ENTITY_VERTEX_OWNER_BINDING_COUNT.as_str()
        ),
        1
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Topology
            && loss.message.contains("1 edge-stride allocation tuple(s)")
            && loss.message.contains("1 oriented-use pair(s)")
            && loss.message.contains("1 vertex-incidence record(s)")
            && loss.message.contains("remain separate")
            && loss.message.contains("bind their adjacent vertex owner")
            && loss.message.contains("0 physical edge(s) have complete")
    }));
}
