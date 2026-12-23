// SPDX-License-Identifier: Apache-2.0
//! End-to-end CATPart decode contracts.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::{wire, EditableDecodeResult};

use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::report::{loss::LossCategory, Severity};

use crate::test_support::test_a5a8::{a8_catpart, inner_no_directory_a8_catpart};
use crate::test_support::test_annotations::assert_source_annotations;
use crate::test_support::test_container::{
    fbb_only_catpart, fbb_only_quad_catpart, fbb_only_quad_unmatched_edge_catpart,
    standard_catpart, standard_catpart_from_streams, tetrahedron_topology_catpart,
    zero_entity_catpart, zero_entity_cylinder_catpart,
    zero_entity_cylinder_parametric_support_catpart,
};
use crate::test_support::test_e5::{e5_catpart, with_e5_preamble};
use crate::test_support::test_topology::{
    fbb_only_quad_point_entries, fbb_only_quad_surface_stream, fbb_only_quad_topology_stream,
    fbb_only_quad_unmatched_edge_topology_stream, visualization_point_table,
};
use crate::variant::Variant;
use crate::CatiaCodec;

mod chart_domains;
mod geometry_depth;
mod give_ups;
mod owned_sheet;
mod presentation;

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        CatiaCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthesized CATPart should decode"),
    )
}

fn assert_valid(result: &EditableDecodeResult) {
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
    assert_source_annotations(&result.source_fidelity().annotations);
    assert!(result.ir().native.namespace_any("catia").is_some());
}

#[test]
fn standard_nested_pipeline_aligns_detection_inspection_and_decode() {
    let bytes = standard_catpart();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CatiaCodec, &bytes),
        Confidence::High
    );

    let summary = CatiaCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("standard CATPart inspection");
    assert_eq!(summary.format(), "catia");
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "MainDataStream"));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "SurfacicReps"));
    assert!(summary
        .notes
        .iter()
        .any(|note| note.contains("standard nested")));

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.points.len(), 3);
    assert_eq!(result.ir().geometry.surfaces.len(), 2);
    assert!(result
        .source_fidelity()
        .retained_records()
        .values()
        .any(|record| record.data().is_some()));
    assert_valid(&result);
}

#[test]
fn standard_nested_pipeline_builds_a_valid_radial_topology_graph() {
    let result = decode(tetrahedron_topology_catpart());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 4);
    assert_eq!(result.ir().geometry.loops.len(), 4);
    assert_eq!(result.ir().geometry.edges.len(), 6);
    assert_eq!(result.ir().geometry.coedges.len(), 12);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::ATTEMPTED_STANDARD_TOPOLOGY_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT.as_str()
        ),
        1
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.severity == Severity::Blocking
            && matches!(
                loss.code.category(),
                LossCategory::Geometry | LossCategory::Topology
            )
    }));
    assert_valid(&result);
}

#[test]
fn fbb_only_pipeline_transfers_carriers_without_inventing_topology() {
    let bytes = fbb_only_catpart();
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::FbbOnly);
    assert!(scan.census.fbb_runs > 0);
    assert_eq!(scan.census.edge_delimiters, 0);

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.surfaces.len(), 2);
    assert!(result.ir().geometry.faces.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.category() == LossCategory::Topology && loss.severity == Severity::Blocking
    }));
    assert_valid(&result);
}

#[test]
fn fbb_only_pipeline_attaches_complete_boundary_topology() {
    let bytes = fbb_only_quad_catpart();
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::FbbOnly);
    assert_eq!(scan.census.edge_delimiters, 0);

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.points.len(), 4);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(result.ir().geometry.coedges.len(), 4);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT.as_str()
        ),
        1
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.severity == Severity::Blocking
            && matches!(
                loss.code.category(),
                LossCategory::Geometry | LossCategory::Topology
            )
    }));
    assert_valid(&result);
}

#[test]
fn fbb_only_pipeline_places_a_row_with_separate_handles_through_the_point_table() {
    let result = decode(fbb_only_quad_unmatched_edge_catpart());
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT.as_str()
        ),
        1
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.severity == Severity::Blocking
            && matches!(
                loss.code.category(),
                LossCategory::Geometry | LossCategory::Topology
            )
    }));
    assert_valid(&result);
}

/// A population without a point table drops its faces as undecoded records,
/// each named by one give-up, and a pinned decode admits them.
#[test]
fn a_pinned_decode_admits_faces_dropped_without_a_point_table() {
    let bytes = standard_catpart_from_streams(
        &fbb_only_quad_topology_stream(),
        &fbb_only_quad_surface_stream(),
    );
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("a pinned decode admits the dropped faces");
    let given_up = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    assert!(!given_up.is_empty());
    for loss in given_up {
        assert_eq!(
            loss.code,
            cadmpeg_ir::unknown::part::record_undecoded_kind()
        );
        assert!(
            loss.message
                .split_whitespace()
                .any(|token| token.starts_with("catia:standard:face#")),
            "{}",
            loss.message
        );
    }
}

#[test]
fn zero_entity_pipeline_binds_parametric_support_without_a_cached_curve() {
    let bytes = zero_entity_cylinder_parametric_support_catpart();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| crate::container::scan_bytes(
            ctx,
            bytes.clone()
        ))
        .expect("scan the container")
        .variant,
        Variant::ZeroEntity
    );

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert!(result.ir().geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
        )
    }));
    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| { matches!(curve.geometry, CurveGeometry::Procedural { .. }) }));
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_ZERO_ENTITY_PARAMETRIC_SURFACE_CURVE_COUNT.as_str()
        ),
        1
    );
    assert_valid(&result);
}

#[test]
fn e5_pipeline_uses_the_coherent_record_stream_over_the_nested_spine() {
    let bytes = e5_catpart();
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::E5Stream);
    assert!(scan.e5_records.is_some());

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert!(result.ir().geometry.curves.iter().any(|curve| {
        matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        )
    }));
    assert!(result.report().notes.iter().any(|note| note.contains("E5")));
    assert_valid(&result);
}

#[test]
fn e5_unclosed_result_transfers_the_nested_fbb_spine() {
    let bytes = with_e5_preamble(fbb_only_quad_catpart());
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::E5Stream);

    let result = decode(bytes);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.points.len(), 4);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::TopologyE5NestedSpineFallback.kind()
    }));
    assert_valid(&result);
}

#[test]
fn a_nested_spine_with_an_open_boundary_graph_leaves_the_e5_route_in_place() {
    // Two FBB populations. The point table ends before the handles of one edge
    // row of the second one.
    let mut main = fbb_only_quad_topology_stream();
    main.extend(fbb_only_quad_unmatched_edge_topology_stream());
    main.extend(visualization_point_table(
        &fbb_only_quad_point_entries()[..18],
    ));
    let surfaces = fbb_only_quad_surface_stream();
    let nested_part =
        standard_catpart_from_streams(&main, &[surfaces.as_slice(), &surfaces].concat());
    let nested = decode(nested_part.clone());
    assert!(!nested.ir().geometry.faces.is_empty());
    let boundary_open = crate::loss::CatiaLossCode::TopologyBoundaryGraphNotEmitted.kind();
    let losses = &nested.report().losses;
    assert!(
        losses.iter().any(|loss| loss.code == boundary_open),
        "{losses:?}"
    );

    let result = decode(with_e5_preamble(nested_part));
    let charged = |code: crate::loss::CatiaLossCode| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert!(result.ir().geometry.faces.is_empty());
    assert_eq!(
        charged(crate::loss::CatiaLossCode::TopologyE5NestedSpineWithheld),
        1
    );
    assert_eq!(
        charged(crate::loss::CatiaLossCode::TopologyE5NestedSpineFallback),
        0
    );
    assert_eq!(
        charged(crate::loss::CatiaLossCode::TopologyBoundaryGraphNotEmitted),
        0
    );
    assert!(result
        .ir()
        .source
        .as_ref()
        .is_some_and(|source| format!("{source:?}").contains("e5")));
    assert_valid(&result);
}

#[test]
fn float_packed_pipeline_recovers_the_external_a8_control_grid() {
    let bytes = a8_catpart();
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::FloatPackedInnerNoFbb);

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert!(result.ir().geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs { .. })
        )
    }));
    assert_eq!(
        result.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("cgm-surface:decafbad")
    );
    assert_valid(&result);
}

#[test]
fn container_only_pipeline_retains_each_variant_without_semantic_transfer() {
    let fixtures = [
        standard_catpart(),
        fbb_only_catpart(),
        zero_entity_cylinder_catpart(),
        e5_catpart(),
        a8_catpart(),
    ];
    for bytes in fixtures {
        let result = EditableDecodeResult::from(
            CatiaCodec
                .decode(
                    &mut Cursor::new(bytes),
                    &DecodeOptions {
                        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                        ..DecodeOptions::default()
                    },
                )
                .expect("container-only CATPart decode"),
        );
        assert!(result.report().container_only());
        assert!(!result.report().geometry_transferred());
        assert!(result.ir().geometry.points.is_empty());
        assert!(result.ir().geometry.surfaces.is_empty());
        assert!(result.ir().geometry.faces.is_empty());
        assert!(result.ir().source.is_some());
        assert!(result.ir().native.namespace_any("catia").is_some());
        assert_valid(&result);
    }
}

fn assert_entity_resource_limit(error: &cadmpeg_ir::DecodeFailure) {
    assert!(
        matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
        ),
        "{error:?}"
    );
}

#[test]
fn container_only_raw_payload_refuses_entity_before_copy() {
    let mut options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    options.policy.limits.max_entities = 0;
    let error = CatiaCodec
        .decode(&mut Cursor::new(standard_catpart()), &options)
        .expect_err("one retained record exceeds zero entities");
    assert!(matches!(error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA retained source record"));
}

#[test]
fn container_only_raw_payload_refuses_retained_bytes_before_copy() {
    let bytes = standard_catpart();
    let retained_len = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container")
    .brep
    .expect("standard B-rep")
    .len();
    let mut cap = u64::try_from(retained_len - 1).expect("small fixture");
    let mut reached = false;
    for _ in 0..512 {
        let mut options = DecodeOptions {
            demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
            ..DecodeOptions::default()
        };
        options.policy.limits.max_retained_bytes = cap;
        match CatiaCodec.decode(&mut Cursor::new(bytes.clone()), &options) {
            Err(cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(
                limit,
            ))) if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                && limit.operation == "retain CATIA raw payload" =>
            {
                reached = true;
                break;
            }
            Err(cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(
                limit,
            ))) if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes => {
                cap = limit
                    .used
                    .checked_add(limit.additional)
                    .expect("bounded fixture");
            }
            other => panic!("raw payload limit not reached: {other:?}"),
        }
    }
    assert!(reached, "raw payload limit was not reached");
}

#[test]
fn full_route_raw_payload_refuses_entity_before_copy() {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 0;
    let error = CatiaCodec
        .decode(&mut Cursor::new(standard_catpart()), &options)
        .expect_err("one retained record exceeds zero entities");
    assert!(matches!(error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA retained source record"));
}

#[test]
fn full_route_raw_payload_refuses_retained_bytes_before_copy() {
    let bytes = standard_catpart();
    let retained_len = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container")
    .brep
    .expect("standard B-rep")
    .len();
    let mut options = DecodeOptions::default();
    options.policy.limits.max_retained_bytes =
        u64::try_from(retained_len - 1).expect("small fixture");
    for _ in 0..1024 {
        let error = CatiaCodec
            .decode(&mut Cursor::new(bytes.clone()), &options)
            .expect_err("retained copy exceeds byte limit");
        let cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit)) =
            error
        else {
            panic!("expected a retained-byte resource refusal");
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::RetainedBytes
        );
        if limit.operation == "retain CATIA raw payload" {
            return;
        }
        options.policy.limits.max_retained_bytes = limit.used + limit.additional;
    }
    panic!("adaptive retained-byte cap did not reach the raw payload copy");
}

#[test]
fn decode_refuses_when_max_entities_is_below_route_entity_count() {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 1;
    let error = CatiaCodec
        .decode(&mut Cursor::new(standard_catpart()), &options)
        .expect_err("max_entities below route entity count must refuse at admission");
    assert_entity_resource_limit(&error);
}

#[test]
fn every_decode_path_populates_v1_annotations() {
    let fixtures = [
        standard_catpart(),
        fbb_only_catpart(),
        zero_entity_catpart(),
        zero_entity_cylinder_catpart(),
        e5_catpart(),
        a8_catpart(),
        inner_no_directory_a8_catpart(),
    ];
    for fixture in fixtures {
        let decoded = EditableDecodeResult::from(
            CatiaCodec
                .decode(&mut Cursor::new(fixture), &DecodeOptions::default())
                .unwrap(),
        );
        assert_source_annotations(&decoded.source_fidelity().annotations);
    }

    let container_only = EditableDecodeResult::from(
        CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    assert_source_annotations(&container_only.source_fidelity().annotations);
}

#[test]
fn fuzz_crash_container_bytes_do_not_panic() {
    let bytes: &[u8] = include_bytes!("test_support/fuzz_catia_container_crash.bin");
    let _ = cadmpeg_test_support::detection::confidence(&CatiaCodec, bytes);
    let _probe = CatiaCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default());
    let _probe = CatiaCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default());
}

#[test]
fn sketch_geometry_without_construction_state_stays_native() {
    use crate::test_support::test_sketch_bindings::{placed_sketch_catpart, placed_sketch_pair};
    let pair = placed_sketch_pair();
    let bytes = placed_sketch_catpart();
    let result = decode(bytes);
    assert_valid(&result);
    let design = &result.ir().design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("one sketch")
    };
    assert!(
        design.sketch_entities.is_empty(),
        "unknown construction state cannot become standard geometry"
    );
    assert!(design.sketch_constraints.is_empty());
    assert!(matches!(
        &sketch.plane,
        cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) if plane.resolved.is_some()
    ));
    let native = result
        .ir()
        .native
        .namespace_any("catia")
        .expect("native namespace");
    let records: Vec<crate::native::CatiaObjectRecord> = native
        .arena_as("object_graph_records")
        .expect("typed object records");
    let entities: Vec<crate::native::entity_record::CatiaEntityRecord> = native
        .arena_as("entity_records")
        .expect("typed entity records");
    let point = records
        .iter()
        .find(|r| r.entity_id() == Some(4))
        .expect("retained point field");
    assert_eq!(point.entity_id(), Some(4));
    assert_eq!(point.owner_entity_id(), Some(3));
    assert_eq!(
        point
            .class
            .as_ref()
            .expect("retained class selector")
            .ordinal,
        6
    );
    let owner = entities
        .iter()
        .find(|e| e.entity_id == 3)
        .expect("retained coordinate owner");
    let crate::native::entity_record::CatiaEntityRecordBody::Nested { value_payload, .. } =
        &owner.body
    else {
        panic!("nested coordinate owner");
    };
    assert_eq!(value_payload, &pair);
    assert!(owner.numeric_pair().is_some());
}

#[test]
fn operation_schema_buckets_stay_native_without_feature_ownership() {
    use crate::test_support::test_container::outer_container_catpart;
    use crate::test_support::test_object_graph::{
        catalog_stream, entity_backed_object_graph, object_graph_record,
    };
    for label in [
        "EdgeFillet",
        "Prism_EndLimit_Length",
        "Prism_ThickThin1",
        "Prism_ThickThin2",
        "Revol_ThickThin1",
        "CircPattern_RadialNumber",
        "Sweep_ThickThin1",
    ] {
        let mut stream = entity_backed_object_graph(
            &[
                object_graph_record(&[0x54, 0x01, 0x85, 0x83, 0x84], &[0xfe]),
                object_graph_record(&[0x12, 0x86, 0x83], &[0xfe]),
                object_graph_record(&[0x14, 0x01, 0x87, 0x82], &[0xfe]),
                object_graph_record(
                    &[0x14, 0x01, 0x88, 0x82],
                    &[0xf5, 0x83, 0x81, 0x83, 0x81, 0x82, 0x81, 0xfe],
                ),
            ],
            &[1, 2, 3, 4],
        );
        stream.extend(catalog_stream(&[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            label,
            "MainTool",
            "EndAngle",
            "ConstraintDYS",
        ]));
        let result = decode(outer_container_catpart(&stream).0);
        let namespace = result
            .ir()
            .native
            .namespace_any("catia")
            .expect("native namespace");
        let objects: Vec<crate::native::CatiaDesignObject> = namespace
            .arena_as("design_objects")
            .expect("native design objects");
        let bucket = objects
            .iter()
            .find(|object| object.owner_entity_id == 1)
            .expect("complete owner declaration retains a native bucket");
        assert_eq!(
            bucket.owner_class.as_ref().map(|class| class.name.as_str()),
            Some(label)
        );
        assert_eq!(bucket.fields.len(), 2);
        assert!(
            result.ir().design.features.is_empty(),
            "schema label {label} has no operation closure"
        );
        let records: Vec<crate::native::CatiaObjectRecord> = namespace
            .arena_as("object_graph_records")
            .expect("native object records");
        assert_eq!(records.len(), 4);
        let constraint = records
            .iter()
            .find(|record| record.entity_id() == Some(4))
            .expect("native constraint field");
        assert_eq!(constraint.class_name(), Some("ConstraintDYS"));
        assert_eq!(
            constraint
                .references
                .iter()
                .map(crate::native::CatiaObjectRecordReference::entity_id)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_valid(&result);
    }
}

#[test]
fn decode_reconstructs_inline_poles_from_nonphysical_extent_order() {
    use crate::test_support::test_container::object_main_catpart;
    use cadmpeg_core::decode::View;

    let stream = crate::test_support::test_a5a8::a8_inline_tail_surface_stream();
    let header_end = 59;
    let grid_end = header_end + 9 * 24;
    let mut physical = stream[header_end..grid_end].to_vec();
    physical.extend_from_slice(&stream[..header_end]);
    physical.extend_from_slice(&stream[grid_end..]);
    let mut file = object_main_catpart(&physical);
    let directory = 32 + physical.len() + 1;
    let descriptor = directory + 16;
    file[descriptor + 80..descriptor + 84].copy_from_slice(&3_u32.to_be_bytes());
    let mut extents = Vec::new();
    for (offset, length, logical) in [
        (16 + 9 * 24, header_end, 0),
        (16, 9 * 24, header_end),
        (16 + grid_end, stream.len() - grid_end, grid_end),
    ] {
        for value in [offset, length, length, logical, 0] {
            extents.extend_from_slice(&u32::try_from(value).unwrap().to_be_bytes());
        }
    }
    file.splice(descriptor + 84..descriptor + 104, extents);
    let directory_length = View::u32_be_at(&file, 28).unwrap() + 40;
    file[28..32].copy_from_slice(&directory_length.to_be_bytes());
    let outer_end = u32::try_from(file.len()).unwrap();
    file[8..12].copy_from_slice(&outer_end.to_be_bytes());
    let expected = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let reconstructed = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .unwrap();
    assert_eq!(reconstructed.ir().geometry, expected.ir().geometry);
    assert_eq!(reconstructed.ir().model, expected.ir().model);
    assert_eq!(reconstructed.ir().geometry.surfaces.len(), 1);
}

mod float_packed_fixtures;

mod nist_ftc_07;

mod selected_shell_plane;

mod native_curved_face_orientation;

mod endpoint_stations;
