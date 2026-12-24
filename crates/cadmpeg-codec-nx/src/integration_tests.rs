// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts over synthesized NX PRT byte images.

use crate::test_support::assert_valid_ir;
use crate::test_support::decode_prt;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_test_support::bytes::put_u16;

use crate::test_support::test_bytes::zlib_compress;
use crate::test_support::test_bytes::MAGIC;
use crate::test_support::test_cfb::legacy_cfb_with_partial_ug_part;
use crate::test_support::test_cfb::legacy_cfb_with_two_streams;
use crate::test_support::test_cfb::legacy_cfb_with_ug_part;
use crate::test_support::test_cfb::legacy_cfb_with_ug_payload;
use crate::test_support::test_deltas::circle_topology_partition_stream;
use crate::test_support::test_deltas::cone_topology_partition_stream;
use crate::test_support::test_deltas::cylinder_topology_partition_stream;
use crate::test_support::test_deltas::deltas_edge_partition_stream;
use crate::test_support::test_deltas::deltas_face_vertex_partition_stream;
use crate::test_support::test_deltas::deltas_fin_partition_stream;
use crate::test_support::test_deltas::deltas_line_partition_stream;
use crate::test_support::test_deltas::deltas_loop_partition_stream;
use crate::test_support::test_deltas::deltas_plane_partition_stream;
use crate::test_support::test_deltas::deltas_point_partition_stream;
use crate::test_support::test_deltas::deltas_shell_partition_stream;
use crate::test_support::test_deltas::ellipse_topology_partition_stream;
use crate::test_support::test_deltas::sphere_topology_partition_stream;
use crate::test_support::test_deltas::swept_surface_topology_partition_stream;
use crate::test_support::test_deltas::torus_topology_partition_stream;
use crate::test_support::test_deltas::whole_sphere_partition_stream;
use crate::test_support::test_prt::boolean_target_body_lineage_prt;
use crate::test_support::test_prt::composed_feature_history_prt;
use crate::test_support::test_prt::extract_body_feature_history_prt;
use crate::test_support::test_prt::offset_store_primary_body_lineage_prt;
use crate::test_support::test_prt::prt_with_arrangements;
use crate::test_support::test_prt::prt_with_named_payloads;
use crate::test_support::test_prt::prt_with_partition;
use crate::test_support::test_prt::prt_with_streams;
use crate::test_support::test_prt::single_part_prt;
use crate::test_support::test_streams::display_jt_basic_stream;
use crate::test_support::test_streams::display_jt_scene_graph_stream;
use crate::test_support::test_streams::display_jt_shape_lod_stream;
use crate::test_support::test_streams::display_jt_string_property_stream;
use crate::test_support::test_streams::external_reference_stream;
use crate::test_support::test_streams::partition_stream;
use crate::test_support::test_streams::pcurve_topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::blend_surface_topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::bspline_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::charted_intersection_curve_topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::offset_surface_topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream;
use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::{Codec, Confidence};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};

use super::NxCodec;

mod assembly_placement;
mod blend_history;
mod body_write;

mod annotation_paths;
mod assembly_occurrences;
mod attachment_containment;
mod current_bodies;
mod declared_bodies;
mod deltas_source;
mod dialect;
mod enlarge;
mod extract_face;
mod intersection;
mod nurbs;
mod part_tolerances;
mod skin_classes;
mod swp104;
mod symbolic_thread;
mod topology;

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(decode_prt(bytes))
}

/// Decode a part whose feature history holds one operation with `record`.
#[track_caller]
fn decode_single_operation(label: &str, record: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    let part = crate::test_support::test_om::composed_feature_history_payload(
        &[(&[0xff; 4], label, record)],
        &[],
    );
    crate::test_support::decode_prt(crate::test_support::test_prt::ug_part_prt(part))
}

fn assert_valid(result: &EditableDecodeResult) {
    assert_valid_ir(result.ir());
    assert!(result.ir().native.namespace_any("nx").is_some());
}

fn one_preview_summary_scan() -> crate::decode::Scan<'static> {
    crate::decode::Scan {
        container: crate::container::Container {
            data: Vec::new().into(),
            layout: crate::container::test_modern_layout(0x06),
            entries: Vec::new(),
            fastload_table: None,
            indexed_section_layouts: std::sync::OnceLock::new(),
            om_section_cache: std::sync::OnceLock::new(),
        },
        streams: vec![crate::parasolid::Stream {
            file_offset: 0,
            consumed: 0,
            compressed: true,
            inflated: Vec::new(),
            body: crate::parasolid::StreamBody::Preview,
            mesh_file: None,
        }],
        untyped: std::cell::RefCell::default(),
    }
}

#[test]
fn inspect_summary_preserves_preview_attributes() {
    let mut scan = one_preview_summary_scan();
    scan.streams[0].file_offset = 123_456_789;
    let summary = crate::inspect::summarize(&scan).expect("summarize the inspection");
    assert_eq!(summary.entries[0].name, "parasolid#0");
    assert_eq!(
        summary.entries[0].attributes,
        std::collections::BTreeMap::from([
            ("file_offset".to_string(), "123456789".to_string()),
            ("kind".to_string(), "preview".to_string()),
        ])
    );
}

fn invalid_legacy_storage_summary_scan() -> crate::decode::Scan<'static> {
    let mut scan = one_preview_summary_scan();
    scan.container.layout = crate::container::ContainerLayout::LegacyCfb {
        version: 6,
        deviations: Vec::new(),
    };
    scan.streams[0].compressed = false;
    scan.streams[0].inflated = vec![1, 2, 3];
    scan.streams[0].consumed = 2;
    scan
}

#[test]
fn inspect_summary_preserves_invalid_legacy_storage_note() {
    let scan = invalid_legacy_storage_summary_scan();
    let summary = crate::inspect::summarize(&scan).expect("summarize the inspection");
    assert!(summary.notes.iter().any(|note| {
        note == "parasolid#0: verbatim container entry stores fewer bytes than it expands to: 2/3"
    }));
}

#[test]
fn legacy_cfb_nx_detection_uses_ug_part_directory_evidence() {
    let bytes = legacy_cfb_with_ug_part();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, &bytes),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, &bytes[..8]),
        Confidence::No
    );

    let summary = NxCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("legacy CFB NX inspection");
    assert_eq!(summary.container_kind, "cfb");
    assert!(summary
        .notes
        .iter()
        .any(|note| note.contains("legacy CFB container")));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.role.as_str() == "parasolid-stream"));

    let result = decode(bytes);
    assert!(!result.report().geometry_transferred());
    assert!(!result.source_fidelity().retained_records().is_empty());
}

#[test]
fn a_parasolid_stream_kept_without_decoding_is_untyped_model_content() {
    let result = decode(legacy_cfb_with_ug_part());
    assert!(!result.report().geometry_transferred());
    let streams = result
        .source_fidelity()
        .retained_records()
        .values()
        .filter(|record| {
            record
                .untyped()
                .contains(&cadmpeg_core::decode::ArenaClass::Model)
        })
        .count();
    assert!(streams > 0);
    assert!(result
        .source_fidelity()
        .unrepresented()
        .contains(&cadmpeg_core::decode::ArenaClass::Model));
}

#[test]
fn legacy_cfb_nx_accepts_a_partial_final_stream_sector() {
    let bytes = legacy_cfb_with_partial_ug_part();
    let summary = NxCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("legacy CFB with a partial stream sector is inspectable");
    assert_eq!(summary.container_kind, "cfb");
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.role.as_str() == "parasolid-stream"));

    let result = decode(bytes);
    assert!(!result.report().geometry_transferred());
    assert!(!result.source_fidelity().retained_records().is_empty());
}

#[test]
fn legacy_cfb_catalogues_logical_stream_spans() {
    let summary = NxCodec
        .inspect(
            &mut Cursor::new(legacy_cfb_with_ug_part()),
            &InspectOptions::default(),
        )
        .expect("legacy CFB inspection");
    let part = summary
        .entries
        .iter()
        .find(|entry| entry.name == "/Root/UG_PART/UG_PART")
        .expect("legacy UG_PART stream entry");
    assert_eq!(part.role.as_str(), "part-payload");
    assert!(part.stored_size().is_some_and(|size| size > 0));
    assert_eq!(part.stored_size(), part.expanded_size());
}

#[test]
fn legacy_cfb_catalogues_each_reachable_stream_in_a_disjoint_logical_span() {
    let bytes = legacy_cfb_with_two_streams();
    let summary = NxCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .expect("legacy CFB multi-stream inspection");
    let part = summary
        .entries
        .iter()
        .find(|entry| entry.name == "/Root/UG_PART/UG_PART")
        .expect("legacy UG_PART stream entry");
    let extra = summary
        .entries
        .iter()
        .find(|entry| entry.name == "/Root/UG_PART/Extra")
        .expect("legacy extra stream entry");
    assert_eq!(part.stored_size(), Some(10 * 512));
    assert_eq!(part.stored_size(), part.expanded_size());
    assert_eq!(extra.role.as_str(), "named-opaque-stream");
    assert_eq!(extra.stored_size(), Some(8 * 512));
    assert_eq!(extra.stored_size(), extra.expanded_size());

    let result = decode(bytes);
    assert!(!result.source_fidelity().retained_records().is_empty());
}

/// The messages of the compound deviations of `bytes` at decode, after checking
/// that inspection states the same ones.
fn legacy_deviations(bytes: &[u8]) -> Vec<String> {
    let noncanonical = crate::loss::NxLossCode::ContainerNoncanonical.kind();
    let messages = |losses: &[cadmpeg_ir::report::loss::LossNote]| -> Vec<String> {
        losses
            .iter()
            .filter(|loss| loss.code == noncanonical)
            .map(|loss| loss.message.clone())
            .collect()
    };
    let summary = NxCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("legacy CFB inspection");
    let decoded = decode(bytes.to_vec());
    let stated = messages(&decoded.report().losses);
    assert_eq!(messages(&summary.losses), stated);
    stated
}

#[test]
fn a_legacy_cfb_stream_with_a_deviating_chain_costs_a_loss() {
    const FAT: usize = 21 * 512;
    let canonical = legacy_cfb_with_two_streams();
    assert!(legacy_deviations(&canonical).is_empty());
    // The last sector of the part stream, and the first of the other stream.
    for (sector, link, stream) in [
        (10, 0xffff_ffff_u32, "UG_PART/UG_PART"),
        (12, 0xffff_ffff, "UG_PART/Extra"),
    ] {
        let mut bytes = canonical.clone();
        bytes[FAT + sector * 4..][..4].copy_from_slice(&link.to_le_bytes());
        let [message] = &legacy_deviations(&bytes)[..] else {
            panic!("one deviation of {stream}");
        };
        assert!(message.starts_with(&format!("{stream}: ")), "{message}");
        let mut options = cadmpeg_ir::codec::DecodeOptions::default();
        options.strictness.pinned = true;
        assert!(NxCodec.decode(&mut Cursor::new(&bytes), &options).is_err());
    }
}

#[test]
fn legacy_cfb_text_wrapped_partition_transfers_its_geometry() {
    let mut payload = b"\x0d\x01UGII  4".to_vec();
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    payload.extend_from_slice(b"**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789**\n");
    payload
        .extend_from_slice(b"**PART1;\nFORMAT=binary;\nGUISE=partition;\n**END_OF_HEADER****\n+");
    payload.extend(zlib_compress(&cone_topology_partition_stream()));
    let member = zlib_compress(&cone_topology_partition_stream());
    let part = legacy_cfb_with_ug_payload(&payload);
    let summary = NxCodec
        .inspect(&mut Cursor::new(&part), &InspectOptions::default())
        .expect("legacy CFB inspection");
    let stream = summary
        .entries
        .iter()
        .find(|entry| entry.name == "parasolid#0")
        .expect("text-wrapped stream entry");
    assert_eq!(
        stream.storage,
        cadmpeg_core::container::EntryStorage::Compressed {
            method: cadmpeg_core::container::CompressionMethod::Zlib,
            stored: Some(u64::try_from(member.len()).unwrap()),
            expanded: Some(u64::try_from(cone_topology_partition_stream().len()).unwrap()),
        }
    );
    let result = decode(part);
    assert!(result.report().geometry_transferred());
    assert!(!result.ir().geometry.faces.is_empty());
    assert!(!result.ir().geometry.surfaces.is_empty());
    assert_valid(&result);
}

#[test]
fn legacy_cfb_detection_rejects_the_compound_signature_without_ug_part_path() {
    let mut bytes = legacy_cfb_with_ug_part();
    let directory_entry = &mut bytes[512 + 2 * 128..512 + 3 * 128];
    for (offset, unit) in "OTHER".encode_utf16().enumerate() {
        put_u16(directory_entry, offset * 2, unit);
    }
    put_u16(directory_entry, 64, 12);

    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, &bytes),
        Confidence::No
    );
}

#[test]
fn splmsstr_pipeline_aligns_detection_inspection_and_parasolid_classification() {
    let bytes = single_part_prt();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, &bytes),
        Confidence::High
    );
    let summary = NxCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("NX inspection");
    assert_eq!(summary.format(), "nx");
    assert_eq!(summary.container_kind, "splmsstr");
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.role.as_str() == "parasolid-stream"));
    assert!(summary.losses.iter().any(|loss| {
        loss.code == crate::loss::NxLossCode::KernelDialectUnverified.kind()
            && loss.message.contains("SCH_TEST_1_9999")
    }));

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert!(!result.source_fidelity().retained_records().is_empty());
    assert_valid(&result);
}

#[test]
fn analytic_topology_pipeline_covers_every_supported_quadric_and_conic_family() {
    let fixtures = [
        topology_partition_stream(),
        circle_topology_partition_stream(),
        ellipse_topology_partition_stream(),
        cylinder_topology_partition_stream(),
        cone_topology_partition_stream(),
        sphere_topology_partition_stream(),
        torus_topology_partition_stream(),
    ];
    for stream in fixtures {
        let result = decode(prt_with_partition(&stream));
        assert!(result.report().geometry_transferred());
        assert!(!result.ir().geometry.faces.is_empty());
        assert!(!result.ir().geometry.surfaces.is_empty());
        assert_valid(&result);
    }
}

#[test]
fn loopless_sphere_face_is_bounded_by_a_vertex_loop_at_each_pole() {
    let result = decode(prt_with_partition(&whole_sphere_partition_stream()));
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.faces[0].loops.stated().count(), 2);
    let mut heights = geometry
        .loops
        .iter()
        .map(|candidate| {
            let cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, .. } = &candidate.boundary
            else {
                panic!("a whole sphere is bounded by vertex loops");
            };
            let vertex = geometry.vertices.iter().find(|v| &v.id == vertex).unwrap();
            let point = geometry
                .points
                .iter()
                .find(|p| p.id == vertex.point)
                .unwrap();
            let position = point.position().get();
            assert_eq!((position.x, position.y), (0.0, 0.0));
            position.z
        })
        .collect::<Vec<_>>();
    heights.sort_by(f64::total_cmp);
    assert_eq!(heights, [-10.0, 10.0]);
    assert_valid(&result);
}

#[test]
fn swept_surface_face_rests_on_a_linear_sweep_of_its_section() {
    let result = decode(prt_with_partition(
        &swept_surface_topology_partition_stream(),
    ));
    let geometry = &result.ir().geometry;
    let surface = geometry
        .surfaces
        .iter()
        .find(|candidate| candidate.id == geometry.faces[0].surface)
        .unwrap();
    let cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } = &surface.geometry
    else {
        panic!("a swept surface is a procedural surface");
    };
    let procedural = geometry
        .procedural_surfaces
        .iter()
        .find(|candidate| &candidate.id == construction)
        .unwrap();
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep(sweep) =
        procedural.definition()
    else {
        panic!("a swept surface is a linear sweep");
    };
    let direction = sweep.direction().get();
    assert_eq!((direction.x, direction.y, direction.z), (0.0, 0.0, 1.0));
    let section = geometry
        .curves
        .iter()
        .find(|candidate| &candidate.id == sweep.directrix())
        .unwrap();
    assert!(matches!(
        section.geometry.solved(),
        Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Line(_))
    ));
}

#[test]
fn freeform_pipeline_binds_nurbs_pcurves_offsets_blends_and_intersections() {
    let fixtures = [
        bspline_partition_stream(),
        pcurve_topology_partition_stream(),
        offset_surface_topology_partition_stream(),
        blend_surface_topology_partition_stream(),
        charted_intersection_curve_topology_partition_stream(),
    ];
    let mut saw_nurbs = false;
    let mut saw_pcurve = false;
    let mut saw_procedural_surface = false;
    let mut saw_procedural_curve = false;
    for stream in fixtures {
        let result = decode(prt_with_partition(&stream));
        saw_nurbs |= result.ir().geometry.curves.iter().any(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            )
        }) || result.ir().geometry.surfaces.iter().any(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            )
        });
        saw_pcurve |= !result.ir().geometry.pcurves.is_empty();
        saw_procedural_surface |= !result.ir().geometry.procedural_surfaces.is_empty();
        saw_procedural_curve |= !result.ir().geometry.procedural_curves.is_empty();
        assert_valid(&result);
    }
    assert!(saw_nurbs);
    assert!(saw_pcurve);
    assert!(saw_procedural_surface);
    assert!(saw_procedural_curve);
}

#[test]
fn unselected_deltas_preserve_primary_geometry_and_topology() {
    let partition = topology_partition_stream();
    let delta_fixtures = [
        deltas_point_partition_stream(),
        deltas_edge_partition_stream(),
        deltas_face_vertex_partition_stream(),
        deltas_loop_partition_stream(),
        deltas_shell_partition_stream(),
        deltas_fin_partition_stream(),
        deltas_line_partition_stream(),
        deltas_plane_partition_stream(),
    ];
    let baseline = decode(prt_with_partition(&partition));
    for deltas in delta_fixtures {
        let result = decode(prt_with_streams(&[&partition, &deltas]));
        assert_eq!(
            json::to_value((&result.ir().geometry, &result.ir().model)).unwrap(),
            json::to_value((&baseline.ir().geometry, &baseline.ir().model)).unwrap()
        );
        assert!(result.report().geometry_transferred());
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert_valid(&result);
    }
}

#[test]
fn display_jt_pipeline_decodes_mesh_scene_lod_and_property_streams() {
    let fixtures = [
        (display_jt_basic_stream(), "display_jt_documents"),
        (
            display_jt_scene_graph_stream(),
            "display_jt_group_node_data",
        ),
        (
            display_jt_shape_lod_stream(),
            "display_jt_shape_lod_elements",
        ),
        (
            display_jt_string_property_stream(),
            "display_jt_string_property_atoms",
        ),
    ];
    for (jt, expected_arena) in fixtures {
        let result = decode(prt_with_named_payloads(&[
            ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
            ("/Root/UG_PART/DisplayJT", jt),
        ]));
        let namespace = result.ir().native.namespace_any("nx").unwrap();
        assert!(!namespace.arenas()[expected_arena].is_empty());
        assert_valid(&result);
    }
}

#[test]
fn object_model_pipeline_projects_composed_feature_history_and_inputs() {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};

    let result = decode(composed_feature_history_prt());
    assert!(!result.ir().design.features.is_empty());
    let namespace = result.ir().native.namespace_any("nx").unwrap();
    assert!(!namespace.arenas()["feature_operation_records"].is_empty());
    assert!(!namespace.arenas()["feature_input_blocks"].is_empty());

    let labels = &namespace.arenas()["feature_operation_labels"];
    let find_feature = |value: &str| {
        let label = labels
            .iter()
            .find(|label| {
                label
                    .field("value")
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .as_deref()
                    == Some(value)
            })
            .expect("operation label");
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(label.id())
            })
            .expect("neutral feature")
    };
    let assert_native_links = |feature: &cadmpeg_ir::design::feature::Feature, arena: &str| {
        let operation_label = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .expect("native feature label");
        let records = namespace.arenas()[arena]
            .iter()
            .filter(|record| {
                record
                    .field("operation_label")
                    .is_some_and(|value| value.as_str() == Some(operation_label))
            })
            .collect::<Vec<_>>();
        assert!(
            !records.is_empty(),
            "{arena} has no records for {operation_label}"
        );
    };
    let csys = find_feature("DATUM_CSYS");
    assert_eq!(csys.name.as_deref(), Some("DATUM_CSYS"));
    let export = CadirEncoder
        .plan(EncodeInput::new(result.ir(), None))
        .expect("CADIR write plan");
    let mut bytes = Vec::new();
    export.write_to(&mut bytes).unwrap();
    let read = cadmpeg_ir::CadIr::from_json(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert!(read
        .design
        .features
        .iter()
        .any(|feature| feature.id == csys.id));
    for arena in [
        "feature_datum_csys_payload_scalar_pairs",
        "feature_datum_csys_payload_fixed_pairs",
        "feature_datum_csys_payload_scalars",
        "feature_datum_csys_descriptors",
    ] {
        assert_native_links(csys, arena);
    }
    let plane = find_feature("DATUM_PLANE");
    for arena in [
        "feature_datum_plane_payload_scalar_pairs",
        "feature_datum_plane_descriptors",
    ] {
        assert_native_links(plane, arena);
    }
    for (arena, owner_field) in [
        ("feature_datum_csys_block_uses", "input_operation_label"),
        ("feature_datum_plane_block_uses", "input_operation_label"),
        (
            "feature_datum_plane_csys_identity_uses",
            "datum_plane_operation_label",
        ),
    ] {
        let mut matched = 0;
        for record in &namespace.arenas()[arena] {
            let owner = record.field(owner_field).unwrap();
            let owner = owner.as_str().unwrap();
            assert!(labels.iter().any(|label| label.id() == owner));
            matched += 1;
        }
        assert!(matched > 0, "{arena} has no synthetic records");
    }
    assert_valid(&result);
}

#[test]
fn object_model_pipeline_projects_extract_body_source_from_offset_store() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::selection::Picks;

    let result = decode(extract_body_feature_history_prt());
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("EXTRACT_BODY"))
        .expect("EXTRACT_BODY feature");
    let FeatureOperation::Extract(extract) = &feature.definition.operation else {
        panic!("extract");
    };
    let Picks::Named(picks) = &extract.source.picks else {
        panic!("named body");
    };
    let [pick] = picks.as_slice() else {
        panic!("one body");
    };
    assert!(
        matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(name) if name.as_str().ends_with(":block#1"))
    );
    assert_eq!(
        extract.source.native.as_deref(),
        Some(["nx:om-object-index#1".to_owned()].as_slice())
    );
    assert_valid(&result);
}

fn feature_of_label<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    suffix: &str,
) -> &'a cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(format!("nx:feature-history:operation-label#{suffix}").as_str())
        })
        .expect("feature of operation label")
}

fn assert_parent(
    feature: &cadmpeg_ir::design::feature::Feature,
    parent: &cadmpeg_ir::design::feature::Feature,
) {
    let operation = json::to_value(&feature.definition.operation).unwrap();
    let picks = &operation["value"]["native_options"]["nx:parents"]["value"]["picks"]["value"];
    assert!(
        picks.as_array().is_some_and(|picks| picks
            .iter()
            .any(|pick| pick["target"]["kind"] == "feature"
                && pick["target"]["value"] == parent.id.as_str())),
        "{operation}"
    );
}

#[test]
fn offset_store_primary_body_history_attaches_exact_writer_dependencies() {
    let result = decode(offset_store_primary_body_lineage_prt());
    let older = feature_of_label(result.ir(), "0000000000-0000000001");
    let newer = feature_of_label(result.ir(), "0000000000-0000000000");
    assert_parent(newer, older);
    assert_valid(&result);
}

#[test]
fn boolean_target_history_attaches_the_target_writer_dependency() {
    let result = decode(boolean_target_body_lineage_prt());
    let oldest = feature_of_label(result.ir(), "0000000000-0000000002");
    let older = feature_of_label(result.ir(), "0000000000-0000000001");
    let followup = feature_of_label(result.ir(), "0000000000-0000000000");
    assert_parent(older, oldest);
    assert_parent(followup, older);
    assert_valid(&result);
}

#[test]
fn document_pipeline_retains_configurations_attributes_external_links_and_opaque_assets() {
    let document = decode(prt_with_arrangements());
    assert_eq!(document.ir().model.attributes.len(), 1);
    assert_eq!(document.ir().design.arrangements.len(), 2);
    let namespace = document.ir().native.namespace_any("nx").unwrap();
    let native = &namespace.arenas()["configurations"];
    let uses = &namespace.arenas()["configuration_attribute_uses"];
    for (name, index, active) in [("Model", 0, true), ("Exploded", 1, false)] {
        let arrangement = document
            .ir()
            .design
            .arrangements
            .iter()
            .find(|arrangement| {
                arrangement
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap();
        let record = native
            .iter()
            .find(|record| {
                Some(record.id())
                    == arrangement
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
            })
            .unwrap();
        assert_eq!(
            record.field("source_index"),
            Some(cadmpeg_core::json!(index))
        );
        let active_use = record.field("active_attribute_use");
        assert_eq!(active_use.is_some(), active);
        if let Some(active_use) = active_use {
            let relation = uses
                .iter()
                .find(|relation| Some(relation.id()) == active_use.as_str())
                .unwrap();
            assert_eq!(
                relation
                    .field("configuration")
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .as_deref(),
                Some(record.id())
            );
        }
    }
    let validation = cadmpeg_ir::validate_neutral_with_source_fidelity(
        document.ir(),
        document.source_fidelity(),
    )
    .unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert_valid(&document);

    let opaque = decode(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/ExternalReferences", external_reference_stream()),
        ("/Root/vendor/private", b"opaque application state".to_vec()),
    ]));
    assert!(!opaque.ir().native_unknowns("nx").unwrap().is_empty());
    assert!(opaque.report().losses.iter().any(|loss| {
        loss.message.contains("ExternalReferences") || loss.message.contains("vendor/private")
    }));
    assert_valid(&opaque);
}

#[test]
fn detect_high_on_magic() {
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, MAGIC),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, &single_part_prt()),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, b"PK\x03\x04 not nx"),
        Confidence::No
    );
    // A Creo/Granite .prt shares the extension but not the magic.
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&NxCodec, b"\xe0\x02\xff\xfeGRANITE"),
        Confidence::No
    );
}

mod sweep_history;
