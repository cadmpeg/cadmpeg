// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode_prt;
use crate::test_support::test_bytes::with_byte;
use crate::test_support::test_bytes::zlib_compress;
use crate::test_support::test_bytes::zlib_compress_at_level;
use crate::test_support::test_streams::display_jt_compressed_document;
use crate::test_support::test_wire::assert_borrowed_matches_owned;
use crate::test_support::test_wire::with_member;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::bytes::push_fields;

fn with_jt_context<T>(
    container: &crate::container::Container,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        container.data.as_ref(),
        |_| {},
        run,
    )
}

fn bounded_lane_count(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    work_bound: &cadmpeg_jt::packets::ArithmeticWorkBound,
    representation: &[u8],
    bindings: u64,
) -> Result<Option<usize>, cadmpeg_core::CodecError> {
    let frames = cadmpeg_jt::elements::jt9_topology_packet_frames(
        ctx,
        work_bound,
        representation,
        bindings,
    )?;
    Ok(frames.map(|frames| frames.len() - 23))
}

fn high_degree_lane_count(representation: &[u8], bindings: u64) -> Option<usize> {
    crate::test_support::with_decode_context(|ctx| {
        bounded_lane_count(
            ctx,
            &cadmpeg_jt::packets::ArithmeticWorkBound::default(),
            representation,
            bindings,
        )
        .expect("compute the JT9 topology high degree lane count")
    })
}

#[test]
fn numerical_followup_jt_transform_accepts_extreme_finite_scales() {
    for scale in [1.0_f32, 1e20, 1e-30] {
        let mut body = 1_u16.to_le_bytes().to_vec();
        body.push(0);
        push_fields(&mut body, "u32:0 u16:1 u16:0x8420");
        for _ in 0..3 {
            body.extend(scale.to_le_bytes());
        }
        let (_, _, _, matrix) =
            cadmpeg_jt::elements::parse_jt9_geometric_transform_body(&body).unwrap();
        let matrix = matrix.get();
        assert_eq!([matrix[0][0], matrix[1][1], matrix[2][2]], [scale; 3]);
    }
}

#[test]
fn range_limits_admit_only_finite_nonnegative_increasing_values() {
    for valid in [vec![], vec![0.0], vec![0.0, 1.0, 2.0]] {
        let admitted = cadmpeg_jt::elements::JtRangeLimits::try_from(valid.clone()).unwrap();
        assert_eq!(
            json::to_value(&admitted).unwrap(),
            cadmpeg_core::json!(valid)
        );
        assert_eq!(
            json::to_vec(&admitted).unwrap(),
            json::to_vec(&Vec::<f32>::from(admitted.clone())).unwrap()
        );
        assert_eq!(
            json::from_value::<cadmpeg_jt::elements::JtRangeLimits>(cadmpeg_core::json!(valid))
                .unwrap(),
            admitted
        );
    }
    for invalid in [
        vec![-1.0],
        vec![1.0, 1.0],
        vec![2.0, 1.0],
        vec![f32::NAN],
        vec![f32::INFINITY],
    ] {
        assert_eq!(
            cadmpeg_jt::elements::JtRangeLimits::try_from(invalid),
            Err("range_limits: expected finite nonnegative strictly increasing distances")
        );
    }
    assert!(serde_json::from_str::<cadmpeg_jt::elements::JtRangeLimits>("[2,1]").is_err());
}

#[test]
fn compression_wire_checks_constants_and_length_without_changing_evidence() {
    let valid = cadmpeg_core::json!({
        "flag": 2, "algorithm": 2, "compressed_data_byte_len": 4,
        "compressed_byte_len": 3, "inflated_sha256": cadmpeg_ir::hash::sha256_hex(b"hash")
    });
    let value: super::DisplayJtCompression = json::from_value(valid.clone()).unwrap();
    assert_eq!(json::to_value(&value).unwrap(), valid);
    assert_borrowed_matches_owned::<_, super::DisplayJtCompressionWire>(&value);
    for (field, invalid) in [
        ("flag", 0),
        ("algorithm", 1),
        ("compressed_data_byte_len", 3),
        ("compressed_byte_len", u32::MAX),
    ] {
        assert!(json::from_value::<super::DisplayJtCompression>(with_member(
            &valid,
            field,
            invalid.into()
        ))
        .is_err());
    }
}

#[test]
fn index_wire_preserves_count_and_rejects_invalid_rows() {
    let wire = r#"{"id":"index","version":9,"declared_count":1,"rows":[{"id":"row","ordinal":0,"header_offset":28,"value":100,"source_offset":8}],"source_offset":0}"#;
    let index: super::DisplayJtIndex = serde_json::from_str(wire).unwrap();
    assert_eq!(index.declared_count(), 1);
    assert_eq!(json::to_string(&index).unwrap(), wire);
    assert_borrowed_matches_owned::<_, super::DisplayJtIndexWire>(&index);
    for (invalid, field) in [
        (
            wire.replace("\"declared_count\":1", "\"declared_count\":7"),
            "declared_count",
        ),
        (wire.replace("\"value\":100", "\"value\":0"), "value"),
        (
            r#"{"id":"index","version":9,"declared_count":0,"rows":[],"source_offset":0}"#
                .to_string(),
            "rows",
        ),
    ] {
        let error = serde_json::from_str::<super::DisplayJtIndex>(&invalid).unwrap_err();
        assert!(error.to_string().contains(field), "{error}");
    }
}

#[test]
fn document_wire_derives_version_numbers_and_rejects_disagreement() {
    let mut wire = cadmpeg_core::json!({
        "id": "document", "index_row": "row",
        "version_field": format!("{:<80}", "Version +0009.005"),
        "format_major": 9, "format_minor": 5, "byte_order": 0,
        "toc_offset": 105, "lsg_segment_id": cadmpeg_ir::native::bytes::NativeBytes::from(vec![0; 16]), "toc_entries": [],
        "physical_byte_len": 105, "source_offset": 0
    });
    let document: super::DisplayJtDocument = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(&document).unwrap(), wire);
    assert_borrowed_matches_owned::<_, super::DisplayJtDocumentWire>(&document);
    assert!(json::from_value::<super::DisplayJtDocument>(with_member(
        &wire,
        "byte_order",
        cadmpeg_core::json!(1)
    ))
    .is_err());
    wire["format_minor"] = cadmpeg_core::json!(6);
    assert!(json::from_value::<super::DisplayJtDocument>(wire).is_err());
}

use super::{DisplayJtMaterialAttribute, FiniteBinary32, UnitBinary32};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::topology::Color;

const EPS_JT_TRANSFORMED_VERTEX: f64 = 1.0e-6;

mod framing;
mod wires;

fn finite<const N: usize>(values: [f32; N]) -> [FiniteBinary32; N] {
    values.map(|value| FiniteBinary32::new(value).expect("fixture values are finite"))
}

#[test]
fn display_jt_index_requires_every_declared_header() {
    use crate::container::{Container, DirEntry, Region};

    crate::test_support::with_decode_context(|ctx| {
        let mut inflated = Vec::new();
        inflated.extend_from_slice(&24_u32.to_le_bytes());
        inflated.extend_from_slice(&[3; 16]);
        inflated.push(1);
        push_fields(&mut inflated, "u32:5 09 08 07 u32:16 ff*16 06 05");
        let compressed = zlib_compress_at_level(&inflated, 1);
        let segment_byte_len =
            24 + 9 + u32::try_from(compressed.len()).expect("fixture value fits u32");
        let data = display_jt_compressed_document(1, &compressed);
        let data_len = cadmpeg_core::decode::u64_from_index(data.len());
        let container = Container {
            data: data.clone().into(),
            layout: crate::container::test_modern_layout(6),
            entries: vec![DirEntry {
                name: "/Root/UG_PART/DisplayJT".to_string(),
                region: Region::Footer,
                body: crate::container::DirEntryBody::File {
                    offset: 0,
                    len: data_len,
                },
            }],
            fastload_table: None,
            indexed_section_layouts: std::sync::OnceLock::new(),
            om_section_cache: std::sync::OnceLock::new(),
        };
        let mut unread = super::DisplayJtUnreadReasons::default();
        let indices = super::display_jt_indices(ctx, &container, &mut unread).unwrap();
        assert_eq!(indices[0].version, 9);
        assert_eq!(indices[0].declared_count(), 1);
        assert_eq!(indices[0].rows.first().header_offset, 28);
        assert_eq!(indices[0].rows.first().value.get(), 100);
        let documents =
            super::display_jt_documents(ctx, &container, &indices, &mut unread).unwrap();
        assert_eq!(
            (documents[0].version.major(), documents[0].version.minor()),
            (9, 4)
        );
        assert_eq!(documents[0].toc_offset, 105);
        assert_eq!(
            documents[0].physical_byte_len,
            137 + u64::from(segment_byte_len)
        );
        assert_eq!(documents[0].toc_entries.len(), 1);
        assert_eq!(documents[0].toc_entries[0].segment_offset, 137);
        assert_eq!(
            documents[0].toc_entries[0].segment_byte_len,
            segment_byte_len
        );
        assert_eq!(documents[0].toc_entries[0].attributes, [0, 0, 0, 1]);
        let segments = with_jt_context(&container, |ctx| {
            super::display_jt_segments(
                &mut super::DisplayJtInflations::new(),
                ctx,
                &container,
                &documents,
                &mut unread,
            )
        })
        .unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].id.matches('#').count(), 1);
        assert!(!segments[0].id.contains(&documents[0].id));
        assert_eq!(segments[0].segment_type, 1);
        assert_eq!(segments[0].segment_byte_len, segment_byte_len);
        let compression = segments[0]
            .compression
            .as_ref()
            .expect("required invariant");
        assert_eq!(
            super::DisplayJtCompressionWire::from(compression.clone()).compressed_data_byte_len,
            u32::try_from(compressed.len()).expect("fixture value fits u32") + 1
        );
        assert_eq!(
            compression.envelope.compressed_byte_len,
            u32::try_from(compressed.len()).expect("fixture value fits u32")
        );
        assert_eq!(
            compression.inflated_sha256,
            cadmpeg_ir::hash::digest::Sha256Digest::digest(&inflated)
        );

        let mut cross_entry = container.clone();
        cross_entry.entries[0].body = crate::container::DirEntryBody::File {
            offset: 0,
            len: data_len - 1,
        };
        cross_entry.entries.push(DirEntry {
            name: "/Root/other".to_string(),
            region: Region::Header,
            body: crate::container::DirEntryBody::File {
                offset: data_len - 1,
                len: 1,
            },
        });
        assert!(
            with_jt_context(&cross_entry, |ctx| super::display_jt_segments(
                &mut super::DisplayJtInflations::new(),
                ctx,
                &cross_entry,
                &documents,
                &mut unread,
            ))
            .unwrap()
            .is_empty()
        );

        let (compressed_elements, sequences) = with_jt_context(&container, |ctx| {
            super::display_jt_compressed_element_sequences(
                &mut super::DisplayJtInflations::new(),
                ctx,
                &container,
                &segments,
                &mut unread,
            )
        })
        .unwrap();
        assert_eq!(compressed_elements.len(), 1);
        assert_eq!(compressed_elements[0].segment_type, 1);
        assert_eq!(compressed_elements[0].object_type_id, [3; 16]);
        assert_eq!(compressed_elements[0].object_id, 5);
        assert_eq!(compressed_elements[0].object_base_type, 1);
        assert_eq!(compressed_elements[0].body_byte_len(), 3);
        assert_eq!(sequences.len(), 1);
        assert_eq!(sequences[0].framed_byte_len(), 48);
        assert_eq!(sequences[0].tail, [6, 5]);

        let mut malformed_compression = container.clone();
        malformed_compression.data.to_mut()[193..197].copy_from_slice(
            &(u32::try_from(compressed.len()).expect("fixture value fits u32") + 2).to_le_bytes(),
        );
        assert!(
            with_jt_context(&malformed_compression, |ctx| super::display_jt_segments(
                &mut super::DisplayJtInflations::new(),
                ctx,
                &malformed_compression,
                &documents,
                &mut unread,
            ))
            .unwrap()
            .is_empty()
        );

        let mut malformed = container;
        malformed.data.to_mut()[28] = b'X';
        assert!(super::display_jt_indices(ctx, &malformed, &mut unread)
            .unwrap()
            .is_empty());
    });
}

#[test]
fn display_jt_shape_lod_requires_canonical_end_marker_and_tail() {
    use super::DisplayJtSegment;
    use crate::container::{Container, DirEntry, Region};

    let object_type_id = [0x5a; 16];
    let body = [9, 8, 7];
    let mut data = Vec::new();
    push_fields(&mut data, "01*16 u32:7 u32:78 u32:24");
    data.extend_from_slice(&object_type_id);
    data.push(4);
    data.extend_from_slice(&42_u32.to_le_bytes());
    data.extend_from_slice(&body);
    push_fields(&mut data, "u32:16 ff*16 01 00 00 00 00 00");
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: Region::Header,
            body: crate::container::DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let segment = DisplayJtSegment {
        id: "segment".to_string(),
        document: "document".to_string(),
        toc_entry: "entry".to_string(),
        segment_id: [1; 16].into(),
        segment_type: 7,
        segment_byte_len: 78,
        payload_sha256: Sha256Digest::digest(&[]),
        compression: None,
        source_offset: 0,
    };
    let elements = with_jt_context(&container, |ctx| {
        super::display_jt_shape_lod_elements(
            ctx,
            &container,
            std::slice::from_ref(&segment),
            &mut super::DisplayJtUnreadReasons::default(),
        )
    })
    .unwrap();
    assert_eq!(elements.len(), 1);
    assert_eq!(elements[0].object_type_id, object_type_id);
    assert_eq!(elements[0].object_id, 42);
    assert_eq!(json::to_value(&elements[0]).unwrap()["object_base_type"], 4);
    assert_eq!(elements[0].body_byte_len, 3);
    let wire = json::to_value(&elements[0]).unwrap();
    for length in [15, 17] {
        let mut invalid = wire.clone();
        invalid["object_type_id"] = cadmpeg_core::json!(vec![0; length]);
        assert!(json::from_value::<super::DisplayJtShapeLodElement>(invalid).is_err());
    }

    let mut malformed = container;
    *malformed
        .data
        .to_mut()
        .last_mut()
        .expect("required invariant") = 1;
    assert!(
        with_jt_context(&malformed, |ctx| super::display_jt_shape_lod_elements(
            ctx,
            &malformed,
            &[segment],
            &mut super::DisplayJtUnreadReasons::default(),
        ))
        .unwrap()
        .is_empty()
    );
}

#[test]
fn display_jt_shape_lod_binding_resolves_property_table_segment_reference() {
    use super::DisplayJtSegment;
    use crate::container::{Container, DirEntry, Region};

    let mut inflated = Vec::new();
    inflated.extend_from_slice(&16_u32.to_le_bytes());
    inflated.extend_from_slice(&[0xff; 16]);

    let mut late_body = vec![1, 0];
    push_fields(
        &mut late_body,
        "u32:0x40000000 u16:1 09*16 u32:7 u32:12 u32:1",
    );
    push_fields(
        &mut inflated,
        "u32:57 e5 5b b0 e0 bd fb d1 11 a3 a7 00 aa 00 d1 09 54",
    );
    inflated.push(8);
    inflated.extend_from_slice(&3_u32.to_le_bytes());
    inflated.extend_from_slice(&late_body);

    let key = "JT_LLPROP_SHAPEIMPL";
    let mut string_body = vec![1, 0, 0, 0, 0, 0x40, 1, 0];
    string_body.extend_from_slice(
        &(u32::try_from(key.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for unit in key.encode_utf16() {
        string_body.extend_from_slice(&unit.to_le_bytes());
    }
    inflated.extend_from_slice(
        &(21_u32 + u32::try_from(string_body.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    push_fields(
        &mut inflated,
        "6e 10 dd 10 c8 2a d1 11 9b 6b 00 80 c7 bb 59 97",
    );
    inflated.push(5);
    inflated.extend_from_slice(&4_u32.to_le_bytes());
    inflated.extend_from_slice(&string_body);
    push_fields(
        &mut inflated,
        "u32:16 ff*16 u16:1 u32:1 u32:2 u32:4 u32:3 u32:0",
    );

    let compressed = zlib_compress(&inflated);
    let mut data = vec![0; 33];
    data.extend_from_slice(&compressed);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: Region::Header,
            body: crate::container::DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let compressed_len = u32::try_from(compressed.len()).expect("fixture value fits u32");
    let scene = DisplayJtSegment {
        id: "scene".into(),
        document: "document".into(),
        toc_entry: "scene-entry".into(),
        segment_id: [1; 16].into(),
        segment_type: 1,
        segment_byte_len: 33 + compressed_len,
        payload_sha256: Sha256Digest::digest(&[]),
        compression: Some(super::DisplayJtCompression {
            envelope: cadmpeg_jt::container::JtCompressionEnvelope::try_new_zlib(
                2,
                compressed_len + 1,
                2,
                compressed_len,
            )
            .expect("valid zlib envelope"),
            inflated_sha256: Sha256Digest::digest(&inflated),
        }),
        source_offset: 0,
    };
    let shape = DisplayJtSegment {
        id: "shape".into(),
        document: "document".into(),
        toc_entry: "shape-entry".into(),
        segment_id: [9; 16].into(),
        segment_type: 7,
        segment_byte_len: 0,
        payload_sha256: Sha256Digest::digest(&[]),
        compression: None,
        source_offset: 0,
    };
    let bindings = with_jt_context(&container, |ctx| {
        super::display_jt_shape_lod_bindings(
            &mut super::DisplayJtInflations::new(),
            ctx,
            &container,
            &[scene, shape],
            &mut super::DisplayJtUnreadReasons::default(),
        )
    })
    .unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].shape_node_object_id, 2);
    assert_eq!(bindings[0].shape_segment, "shape");
    assert_eq!(bindings[0].payload_object_id, 12);
    assert_eq!(bindings[0].key, key);
}

#[test]
fn jt_scene_binding_transfers_visible_triangles_in_document_units() {
    use super::{
        DisplayJtBaseNodeData, DisplayJtCompressedElement, DisplayJtCompressedVertexRecordsHeader,
        DisplayJtGeometricTransformAttribute, DisplayJtGroupNodeData, DisplayJtInstanceNode,
        DisplayJtPolygonMesh, DisplayJtShapeLodBinding, DisplayJtShapeLodElement,
        DisplayJtTriStripShapeNode, DisplayJtVertexColors, DisplayJtVertexCoordinateArrayHeader,
        DisplayJtVertexCoordinates, DisplayJtVertexFlags, DisplayJtVertexNormals,
        DisplayJtVertexTextureCoordinates,
    };

    let mesh = DisplayJtPolygonMesh::try_from(super::DisplayJtPolygonMeshWire {
        id: "native-mesh".into(),
        topology: "topology".into(),
        coordinate_header: "coordinate-header".into(),
        polygons: vec![vec![0, 1, 2], vec![2, 1, 0, 2]],
        vertex_attribute_indices: vec![vec![Some(0), Some(1), Some(2)], vec![None; 4]],
        polygon_groups: vec![4, -1],
        polygon_flags: vec![0, 0],
        source_offset: 80,
    })
    .unwrap();
    let wire = json::to_value(&mesh).unwrap();
    assert_eq!(
        json::from_value::<DisplayJtPolygonMesh>(wire.clone()).unwrap(),
        mesh
    );
    for field in [
        "polygons",
        "vertex_attribute_indices",
        "polygon_groups",
        "polygon_flags",
    ] {
        let mut invalid = wire.clone();
        invalid[field].as_array_mut().unwrap().pop();
        assert!(json::from_value::<DisplayJtPolygonMesh>(invalid).is_err());
    }
    let coordinates = DisplayJtVertexCoordinates {
        id: "coordinates".into(),
        header: "coordinate-header".into(),
        points_m: vec![
            finite([0.0, 0.0, 0.0]),
            finite([0.001, 0.0, 0.0]),
            finite([0.0, 0.002, 0.0]),
        ],
        coordinate_hash: 0,
        byte_len: 4,
        source_offset: 90,
    };
    let header = DisplayJtVertexCoordinateArrayHeader {
        id: "coordinate-header".into(),
        element: "shape-element".into(),
        unique_vertex_count: 3,
        component_count: 3,
        component_ranges: [super::QuantizedRange::ZERO; 3],
        component_quantization_bits: [0; 3].into(),
        compressed_components_byte_len: 4,
        compressed_components_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 60,
    };
    let shape_element = DisplayJtShapeLodElement {
        id: "shape-element".into(),
        segment: "shape-segment".into(),
        ordinal: 0,
        object_type_id: [0; 16].into(),
        object_id: 7,
        object_base_type: crate::native::ConstU8,
        body_byte_len: 0,
        body_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 100,
    };
    let binding = DisplayJtShapeLodBinding {
        id: "binding".into(),
        scene_segment: "scene-segment".into(),
        table_version: 1,
        shape_node_object_id: 9,
        key_object_id: 1,
        key: "JT_LLPROP_SHAPEIMPL".into(),
        value_object_id: 2,
        state_flags: 0,
        property_version: 1,
        shape_segment: "shape-segment".into(),
        payload_object_id: 7,
        reserved_value: 1,
        source_offset: 110,
    };
    let base = DisplayJtBaseNodeData {
        id: "base".into(),
        element: "scene-element".into(),
        object_type_id: [0; 16].into(),
        object_id: 9,
        version: 1,
        flags: 0,
        attribute_object_ids: vec![10, 13],
        family_data_byte_len: 0,
        family_data_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 120,
    };
    let compressed = DisplayJtCompressedElement {
        id: "scene-element".into(),
        segment: "scene-segment".into(),
        segment_type: 1,
        ordinal: 0,
        object_type_id: [0; 16].into(),
        object_base_type: 2,
        object_id: 9,
        body_byte_len: 0.try_into().unwrap(),
        body_sha256: "00".repeat(32).try_into().unwrap(),
        inflated_offset: 0,
        source_offset: 120,
    };
    let instance_base = DisplayJtBaseNodeData {
        id: "instance-base".into(),
        element: "instance-element".into(),
        object_type_id: [0; 16].into(),
        object_id: 11,
        version: 1,
        flags: 0,
        attribute_object_ids: Vec::new(),
        family_data_byte_len: 6,
        family_data_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 122,
    };
    let instance_element = DisplayJtCompressedElement {
        id: "instance-element".into(),
        segment: "scene-segment".into(),
        segment_type: 1,
        ordinal: 1,
        object_type_id: [0; 16].into(),
        object_base_type: 0,
        object_id: 11,
        body_byte_len: 0.try_into().unwrap(),
        body_sha256: "00".repeat(32).try_into().unwrap(),
        inflated_offset: 0,
        source_offset: 122,
    };
    let instance = DisplayJtInstanceNode {
        id: "instance-node".into(),
        base_node: "instance-base".into(),
        object_id: 11,
        version: 1,
        child_object_id: 9,
        source_offset: 122,
    };
    let mut second_instance_base = instance_base.clone();
    second_instance_base.id = "second-instance-base".into();
    second_instance_base.element = "second-instance-element".into();
    second_instance_base.object_id = 12;
    second_instance_base.source_offset = 123;
    let mut second_instance_element = instance_element.clone();
    second_instance_element.id = "second-instance-element".into();
    second_instance_element.ordinal = 2;
    second_instance_element.object_id = 12;
    second_instance_element.source_offset = 123;
    let second_instance = DisplayJtInstanceNode {
        id: "second-instance-node".into(),
        base_node: "second-instance-base".into(),
        object_id: 12,
        version: 1,
        child_object_id: 9,
        source_offset: 123,
    };
    let group_base = DisplayJtBaseNodeData {
        id: "group-base".into(),
        element: "group-element".into(),
        object_type_id: [0; 16].into(),
        object_id: 20,
        version: 1,
        flags: 0,
        attribute_object_ids: Vec::new(),
        family_data_byte_len: 14,
        family_data_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 124,
    };
    let group_element = DisplayJtCompressedElement {
        id: "group-element".into(),
        segment: "scene-segment".into(),
        segment_type: 1,
        ordinal: 3,
        object_type_id: [0; 16].into(),
        object_base_type: 1,
        object_id: 20,
        body_byte_len: 0.try_into().unwrap(),
        body_sha256: "00".repeat(32).try_into().unwrap(),
        inflated_offset: 0,
        source_offset: 124,
    };
    let group = DisplayJtGroupNodeData {
        id: "group-node".into(),
        base_node: "group-base".into(),
        object_id: 20,
        version: 1,
        child_object_ids: vec![11, 12],
        family_data_byte_len: 0,
        family_data_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 124,
    };
    let mut ignored_group_base = group_base.clone();
    ignored_group_base.id = "ignored-group-base".into();
    ignored_group_base.element = "ignored-group-element".into();
    ignored_group_base.object_id = 21;
    ignored_group_base.flags = 1;
    ignored_group_base.source_offset = 125;
    let mut ignored_group_element = group_element.clone();
    ignored_group_element.id = "ignored-group-element".into();
    ignored_group_element.ordinal = 4;
    ignored_group_element.object_id = 21;
    ignored_group_element.source_offset = 125;
    let ignored_group = DisplayJtGroupNodeData {
        id: "ignored-group-node".into(),
        base_node: "ignored-group-base".into(),
        object_id: 21,
        version: 1,
        child_object_ids: vec![9],
        family_data_byte_len: 0,
        family_data_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 125,
    };
    let transform = DisplayJtGeometricTransformAttribute {
        id: "transform".into(),
        element: "scene-element".into(),
        object_id: 10,
        state_flags: 0,
        field_inhibit_flags: 0,
        stored_values_mask: 0xffff,
        matrix: cadmpeg_jt::elements::JtTransformMatrix::try_from([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 3.0, 0.0, 0.0],
            [0.0, 0.0, 4.0, 0.0],
            [0.01, 0.02, 0.03, 1.0],
        ])
        .unwrap(),
        source_offset: 121,
    };
    let material_element = DisplayJtCompressedElement {
        id: "material-element".into(),
        segment: "scene-segment".into(),
        segment_type: 1,
        ordinal: 5,
        object_type_id: [0; 16].into(),
        object_base_type: 3,
        object_id: 13,
        body_byte_len: 0.try_into().unwrap(),
        body_sha256: "00".repeat(32).try_into().unwrap(),
        inflated_offset: 0,
        source_offset: 126,
    };
    let material = DisplayJtMaterialAttribute {
        id: "material".into(),
        element: "material-element".into(),
        object_id: 13,
        state_flags: 0,
        field_inhibit_flags: 0,
        version: cadmpeg_jt::elements::JtMaterialVersion::One,
        data_flags: 0x20,
        ambient: super::jt_rgba_from_wire([0.1, 0.1, 0.1, 1.0]).unwrap(),
        diffuse: super::jt_rgba_from_wire([0.2, 0.3, 0.4, 0.5]).unwrap(),
        specular: super::jt_rgba_from_wire([0.0, 0.0, 0.0, 1.0]).unwrap(),
        emission: super::jt_rgba_from_wire([0.0, 0.0, 0.0, 1.0]).unwrap(),
        shininess: cadmpeg_jt::elements::JtShininess::new(1.0).unwrap(),
        source_offset: 126,
    };
    let material_wire = json::to_value(&material).unwrap();
    assert_eq!(
        json::from_value::<DisplayJtMaterialAttribute>(material_wire.clone()).unwrap(),
        material
    );
    for (version, reflectivity) in [(1, Some(0.5)), (2, None), (3, None), (2, Some(-0.5))] {
        let mut wire = material_wire.clone();
        wire["version"] = version.into();
        wire["reflectivity"] = cadmpeg_core::json!(reflectivity);
        assert!(json::from_value::<DisplayJtMaterialAttribute>(wire).is_err());
    }
    let node = DisplayJtTriStripShapeNode {
        id: "shape-node".into(),
        base_node: "base".into(),
        object_id: 9,
        reserved_bounds: cadmpeg_jt::elements::JtBounds::try_from([[0.0; 3]; 2]).unwrap(),
        untransformed_bounds: cadmpeg_jt::elements::JtBounds::try_from([[0.0; 3]; 2]).unwrap(),
        area: cadmpeg_jt::elements::JtArea::new(0.0).unwrap(),
        vertex_count_range: [0, 0],
        node_count_range: [0, 0],
        polygon_count_range: [0, 0],
        memory_byte_len: 0,
        compression_level: 0.0.try_into().unwrap(),
        vertex_version: cadmpeg_jt::elements::JtVertexVersion::One,
        vertex_bindings: 2,
        vertex_quantization_bits: 0,
        normal_quantization_factor: 0,
        texture_quantization_bits: 0,
        color_quantization_bits: 0,
        source_offset: 120,
    };
    let node_wire = json::to_value(&node).unwrap();
    assert_eq!(
        json::from_value::<DisplayJtTriStripShapeNode>(node_wire.clone()).unwrap(),
        node
    );
    for level in [0.0, 1.0] {
        assert!(json::from_value::<DisplayJtTriStripShapeNode>(with_member(
            &node_wire,
            "compression_level",
            cadmpeg_core::json!(level)
        ))
        .is_ok());
    }
    for level in [-0.25, 1.25] {
        assert!(json::from_value::<DisplayJtTriStripShapeNode>(with_member(
            &node_wire,
            "compression_level",
            cadmpeg_core::json!(level)
        ))
        .unwrap_err()
        .to_string()
        .contains("compression_level"));
    }
    for level in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(super::UnitBinary32::try_from(level).is_err());
    }
    for (version, bindings) in [(1, Some(4)), (2, None), (3, None)] {
        let mut wire = node_wire.clone();
        wire["vertex_version"] = version.into();
        wire["version_2_vertex_bindings"] = cadmpeg_core::json!(bindings);
        assert!(json::from_value::<DisplayJtTriStripShapeNode>(wire).is_err());
    }
    let vertex_header = DisplayJtCompressedVertexRecordsHeader {
        id: "vertex-header".into(),
        element: "shape-element".into(),
        vertex_bindings: 0x15a,
        vertex_quantization_bits: 0,
        normal_quantization_factor: 0,
        texture_quantization_bits: 0,
        color_quantization_bits: 0,
        topological_vertex_count: 3,
        vertex_attribute_count: 3,
        compressed_arrays_byte_len: 0,
        compressed_arrays_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 80,
    };
    let normals = DisplayJtVertexNormals {
        id: "normals".into(),
        vertex_records_header: "vertex-header".into(),
        normals: vec![
            finite([1.0, 0.0, 0.0]),
            finite([0.0, 1.0, 0.0]),
            finite([0.0, 0.0, 1.0]),
        ],
        normal_hash: 0,
        byte_len: 4,
        source_offset: 94,
    };
    let colors = DisplayJtVertexColors {
        id: "colors".into(),
        vertex_records_header: "vertex-header".into(),
        colors: vec![
            finite([1.0, 0.0, 0.0, 1.0]),
            finite([0.0, 1.0, 0.0, 0.5]),
            finite([0.0, 0.0, 1.0, 0.25]),
        ],
        color_hash: 0,
        byte_len: 4,
        source_offset: 98,
    };
    let texture_coordinates = DisplayJtVertexTextureCoordinates {
        id: "texture".into(),
        vertex_records_header: "vertex-header".into(),
        channel: 0,
        values: vec![
            finite([0.0, 0.0]).to_vec(),
            finite([1.0, 0.0]).to_vec(),
            finite([0.0, 1.0]).to_vec(),
        ],
        texture_coordinate_hash: 0,
        byte_len: 4,
        source_offset: 102,
    };
    let vertex_flags = DisplayJtVertexFlags {
        id: "flags".into(),
        vertex_records_header: "vertex-header".into(),
        values: vec![0, 1, 0],
        byte_len: 4,
        source_offset: 106,
    };

    let inputs = super::DisplayJtTessellationInputs {
        meshes: &[mesh],
        coordinates: &[coordinates],
        normals: &[normals],
        colors: &[colors],
        texture_coordinates: &[texture_coordinates],
        vertex_flags: &[vertex_flags],
        vertex_headers: &[vertex_header],
        coordinate_headers: &[header],
        shape_elements: &[shape_element],
        bindings: &[binding],
        shape_nodes: &[node],
        base_nodes: &[
            base,
            instance_base,
            second_instance_base,
            group_base,
            ignored_group_base,
        ],
        group_nodes: &[group, ignored_group],
        instance_nodes: &[instance, second_instance],
        transforms: &[transform],
        materials: &[material],
        compressed_elements: &[
            compressed,
            instance_element,
            second_instance_element,
            group_element,
            ignored_group_element,
            material_element,
        ],
    };
    let tessellations = crate::test_support::with_decode_context(|ctx| {
        super::display_jt_tessellations(ctx, &inputs, &mut Vec::new())
    })
    .expect("complete scene binding");
    assert_eq!(tessellations.len(), 2);
    assert!((tessellations[0].0.vertices()[1].x - 12.0).abs() < EPS_JT_TRANSFORMED_VERTEX);
    assert!((tessellations[0].0.vertices()[2].y - 26.0).abs() < EPS_JT_TRANSFORMED_VERTEX);
    assert_eq!(tessellations[0].0.triangles(), vec![[0, 1, 2]]);
    assert_eq!(
        tessellations[0].0.vertex_normals()[1],
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
    );
    assert_eq!(
        tessellations[0]
            .0
            .source_object
            .as_ref()
            .expect("required invariant")
            .object_id,
        "shape-node"
    );
    assert_eq!(
        tessellations[0]
            .0
            .source_object
            .as_ref()
            .expect("required invariant")
            .instance_path,
        ["instance-node"]
    );
    assert_eq!(
        tessellations[0]
            .2
            .as_ref()
            .and_then(|(color, _)| color.as_ref()),
        Some(
            &Color::new(
                f64::from(0.2_f32),
                f64::from(0.3_f32),
                f64::from(0.4_f32),
                0.5
            )
            .expect("valid color")
        )
    );
    assert_eq!(
        tessellations[1]
            .0
            .source_object
            .as_ref()
            .expect("required invariant")
            .instance_path,
        ["second-instance-node"]
    );
    assert_eq!(tessellations[0].0.channels().len(), 3);
    assert_eq!(
        tessellations[0].0.channels()[0].kind(),
        "nx:jt-color-binding-1"
    );
    assert_eq!(tessellations[0].0.channels()[0].item_size(), 16);
    assert_eq!(tessellations[0].0.channels()[0].flags(), None);
    assert_eq!(tessellations[0].0.channels()[0].count(), 3);
    assert_eq!(
        &tessellations[0].0.channels()[0].data()[16..32],
        &[
            0.0_f32.to_le_bytes(),
            1.0_f32.to_le_bytes(),
            0.0_f32.to_le_bytes(),
            0.5_f32.to_le_bytes(),
        ]
        .concat()
    );
    assert_eq!(
        tessellations[0].0.channels()[1].kind(),
        "nx:jt-texture-0-channel-0-binding-1"
    );
    assert_eq!(tessellations[0].0.channels()[1].item_size(), 8);
    assert_eq!(tessellations[0].0.channels()[1].flags(), None);
    assert_eq!(tessellations[0].0.channels()[1].count(), 3);
    assert_eq!(
        &tessellations[0].0.channels()[1].data()[16..24],
        &[0.0_f32.to_le_bytes(), 1.0_f32.to_le_bytes()].concat()
    );
    assert_eq!(
        tessellations[0].0.channels()[2].kind(),
        "nx:jt-vertex-flags"
    );
    assert_eq!(tessellations[0].0.channels()[2].item_size(), 4);
    assert_eq!(tessellations[0].0.channels()[2].count(), 3);
    assert_eq!(
        tessellations[0].0.channels()[2].data(),
        [
            0_u32.to_le_bytes(),
            1_u32.to_le_bytes(),
            0_u32.to_le_bytes(),
        ]
        .concat()
    );
    assert_eq!(tessellations[0].1, 120);

    let mirrored = DisplayJtGeometricTransformAttribute {
        matrix: cadmpeg_jt::elements::JtTransformMatrix::try_from([
            [-2.0, 0.0, 0.0, 0.0],
            [0.0, 3.0, 0.0, 0.0],
            [0.0, 0.0, 4.0, 0.0],
            [0.01, 0.02, 0.03, 1.0],
        ])
        .unwrap(),
        ..inputs.transforms[0].clone()
    };
    let mirrored = crate::test_support::with_decode_context(|ctx| {
        super::display_jt_tessellations(
            ctx,
            &super::DisplayJtTessellationInputs {
                transforms: &[mirrored],
                ..inputs
            },
            &mut Vec::new(),
        )
    })
    .expect("mirrored scene binding");
    let mirrored = &mirrored[0].0;
    assert!((mirrored.vertices()[1].x - 8.0).abs() < EPS_JT_TRANSFORMED_VERTEX);
    assert_eq!(mirrored.triangles(), vec![[0, 2, 1]]);
    assert_eq!(
        mirrored.vertex_normals()[..2],
        [
            cadmpeg_ir::math::Vector3::new(-1.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
        ]
    );

    let mesh = &tessellations[0].0;
    let copy = mesh.vertex_count() * std::mem::size_of::<cadmpeg_ir::scalar::FinitePoint3>()
        + mesh.triangle_count() * std::mem::size_of::<[u32; 3]>()
        + mesh.vertex_normals().len() * std::mem::size_of::<cadmpeg_ir::scalar::FiniteVector3>()
        + mesh
            .channels()
            .iter()
            .map(|channel| channel.data().len())
            .sum::<usize>();
    let both_copies = cadmpeg_core::decode::u64_from_index(2 * copy);
    for (limit, admitted) in [(both_copies, true), (both_copies - 1, false)] {
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &[],
            |policy| policy.limits.max_retained_bytes = limit,
            |ctx| match super::display_jt_tessellations(ctx, &inputs, &mut Vec::new()) {
                Ok(tessellations) => {
                    assert!(admitted);
                    assert_eq!(tessellations.len(), 2);
                }
                Err(error) => {
                    assert!(!admitted);
                    assert!(
                        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
                        if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                            && limit.operation == "retain NX JT tessellation")
                    );
                }
            },
        );
    }
}

#[test]
fn jt9_topology_bounds_variable_high_degree_lane_count() {
    fn representation(high_degree_lanes: usize, topological_vertices: u32) -> Vec<u8> {
        let mut bytes = vec![0; (21 + high_degree_lanes + 2) * 4];
        push_fields(&mut bytes, "u32:0x12345678 u64:10 18 0d 10 08");
        bytes.extend_from_slice(&topological_vertices.to_le_bytes());
        if topological_vertices != 0 {
            bytes.extend_from_slice(&(topological_vertices + 1).to_le_bytes());
        }
        bytes
    }

    let empty = representation(1, 0);
    assert_eq!(high_degree_lane_count(&empty, 10), Some(1));
    let populated = representation(13, 20);
    assert_eq!(high_degree_lane_count(&populated, 10), Some(13));
    let beyond_legacy_ceiling = representation(65, 20);
    assert_eq!(high_degree_lane_count(&beyond_legacy_ceiling, 10), Some(65));
    assert_eq!(high_degree_lane_count(&populated, 11), None);
}

#[test]
fn jt9_topology_lookahead_returns_packet_nesting_refusal() {
    let representation = vec![0; 21 * 4];

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &representation,
        |policy| {
            policy.limits.max_recursion_depth = 0;
        },
        |ctx| {
            let error = bounded_lane_count(
                ctx,
                &cadmpeg_jt::packets::ArithmeticWorkBound::default(),
                &representation,
                10,
            )
            .expect_err("the packet frame exceeds the nesting limit");
            assert!(matches!(
                error,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
                        && limit.operation == "frame JT integer packet"
            ));
        },
    );
}

#[test]
fn jt9_lane_search_probes_past_the_lanes_mark_the_bound_only_on_failure() {
    let bindings = 0x0041_0000_0000_0003_u64;
    let mut representation = vec![0; 96];
    representation.extend(1_000_000_u32.to_le_bytes());
    representation.extend(bindings.to_le_bytes());
    representation.extend([24, 0, 0, 0]);
    representation.resize(400, 0);

    crate::test_support::with_decode_context(|ctx| {
        let probe = cadmpeg_jt::packets::ArithmeticWorkBound::default();
        assert!(
            cadmpeg_jt::packets::frame_int32_cdp2(ctx, &probe, &representation[96..])
                .unwrap()
                .is_none()
        );
        assert!(probe.reached());

        let bound = cadmpeg_jt::packets::ArithmeticWorkBound::default();
        let lane_count = bounded_lane_count(ctx, &bound, &representation, bindings).unwrap();
        assert_eq!(lane_count, Some(1));
        assert!(!bound.reached());

        let lane_count = bounded_lane_count(ctx, &bound, &representation, bindings + 1).unwrap();
        assert_eq!(lane_count, None);
        assert!(bound.reached());
    });
}

#[test]
fn display_jt_base_node_body_bounds_ordered_attribute_ids() {
    let mut body = Vec::new();
    push_fields(&mut body, "u16:1 u32:0x20 u32:2 u32:7 u32:9 04 03 02 01");
    let (version, flags, attributes, family) =
        cadmpeg_jt::elements::parse_base_node_body(&body, 9).expect("required invariant");
    assert_eq!(version, 1);
    assert_eq!(flags, 0x20);
    let attributes = super::read_object_ids(attributes);
    assert_eq!(attributes, [7, 9]);
    assert_eq!(family, [4, 3, 2, 1]);

    body.truncate(17);
    assert!(cadmpeg_jt::elements::parse_base_node_body(&body, 9).is_none());

    let mut modern = vec![2];
    push_fields(&mut modern, "u32:0x40 u32:1 u32:11 aa");
    let (version, flags, attributes, family) =
        cadmpeg_jt::elements::parse_base_node_body(&modern, 10).expect("required invariant");
    assert_eq!((version, flags), (2, 0x40));
    let attributes = super::read_object_ids(attributes);
    assert_eq!(attributes, [11]);
    assert_eq!(family, [0xaa]);
}

#[test]
fn display_jt9_tri_strip_shape_node_requires_exact_shape_data() {
    let mut body = Vec::new();
    push_fields(&mut body, "u16:1 u32:0x20 u32:0 u16:1");
    for value in [0.0_f32, 1.0, 2.0, 3.0, 4.0, 5.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    for value in [-3.0_f32, -2.0, -1.0, 0.0, 1.0, 2.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.extend_from_slice(&6.0_f32.to_le_bytes());
    for value in [7_i32, 8, 9, 10, 11, 12] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    push_fields(
        &mut body,
        "u32:4096 f32:0.75 u16:2 u64:0x102 18 0d 10 08 u64:0x304",
    );

    let node = cadmpeg_jt::elements::parse_jt9_tri_strip_shape_node_body(&body)
        .expect("required invariant");
    assert_eq!(
        node.reserved_bounds.get(),
        [[0.0, 1.0, 2.0], [3.0, 4.0, 5.0]]
    );
    assert_eq!(
        node.untransformed_bounds.get(),
        [[-3.0, -2.0, -1.0], [0.0, 1.0, 2.0]]
    );
    assert_eq!(node.area.get(), 6.0);
    assert_eq!(node.vertex_count_range, [7, 8]);
    assert_eq!(node.node_count_range, [9, 10]);
    assert_eq!(node.polygon_count_range, [11, 12]);
    assert_eq!(node.memory_byte_len, 4096);
    assert_eq!(f32::from(node.compression_level), 0.75);
    assert_eq!(node.vertex_version.into_wire().0, 2);
    assert_eq!(node.vertex_bindings, 0x102);
    assert_eq!(node.vertex_quantization_bits, 24);
    assert_eq!(node.normal_quantization_factor, 13);
    assert_eq!(node.texture_quantization_bits, 16);
    assert_eq!(node.color_quantization_bits, 8);
    assert_eq!(node.vertex_version.into_wire().1, Some(0x304));

    let mut malformed = body.clone();
    malformed[60..64].copy_from_slice(&(-1.0_f32).to_le_bytes());
    assert!(cadmpeg_jt::elements::parse_jt9_tri_strip_shape_node_body(&malformed).is_none());
    assert!(
        cadmpeg_jt::elements::parse_jt9_tri_strip_shape_node_body(&with_byte(&body, 109, 25))
            .is_none()
    );
    body.truncate(body.len() - 8);
    assert!(cadmpeg_jt::elements::parse_jt9_tri_strip_shape_node_body(&body).is_none());
}

#[test]
fn display_jt9_geometric_transform_reconstructs_sparse_affine_matrix() {
    let mut body = 1_u16.to_le_bytes().to_vec();
    push_fields(&mut body, "08 u32:0 u16:1 u16:0x000e");
    for value in [1.25_f32, -2.5, 4.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    let (state, inhibit, mask, matrix) =
        cadmpeg_jt::elements::parse_jt9_geometric_transform_body(&body)
            .expect("required invariant");
    assert_eq!(state, 0x08);
    assert_eq!(inhibit, 0);
    assert_eq!(mask, 0x000e);
    assert_eq!(matrix.get()[0], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(matrix.get()[3], [1.25, -2.5, 4.0, 1.0]);

    body[2] = 0x10;
    assert!(cadmpeg_jt::elements::parse_jt9_geometric_transform_body(&body).is_none());

    let mut shear = 1_u16.to_le_bytes().to_vec();
    shear.push(0);
    push_fields(&mut shear, "u32:0 u16:1 u16:0x4800 f32:0.5 f32:0.5");
    assert!(cadmpeg_jt::elements::parse_jt9_geometric_transform_body(&shear).is_none());
}

#[test]
fn display_jt9_material_requires_complete_bounded_components() {
    let mut body = 1_u16.to_le_bytes().to_vec();
    push_fields(&mut body, "02 u32:0x41 u16:2 u16:0x3990");
    for color in [
        [0.1_f32, 0.2, 0.3, 1.0],
        [0.4_f32, 0.5, 0.6, 0.75],
        [0.7_f32, 0.8, 0.9, 1.0],
        [0.0_f32, 0.1, 0.2, 1.0],
    ] {
        for component in color {
            body.extend_from_slice(&component.to_le_bytes());
        }
    }
    body.extend_from_slice(&64.0_f32.to_le_bytes());
    body.extend_from_slice(&0.25_f32.to_le_bytes());
    let (state, inhibit, version, flags, colors, shininess) =
        cadmpeg_jt::elements::parse_jt9_material_body(&body).expect("required invariant");
    let (version, reflectivity) = version.into_wire();
    assert_eq!(state, 0x02);
    assert_eq!(inhibit, 0x41);
    assert_eq!(version, 2);
    assert_eq!(flags, 0x3990);
    assert_eq!(colors[1].map(UnitBinary32::get), [0.4, 0.5, 0.6, 0.75]);
    assert_eq!(shininess.get(), 64.0);
    assert_eq!(reflectivity, Some(0.25));

    let mut invalid = body.clone();
    invalid[27..31].copy_from_slice(&1.1_f32.to_le_bytes());
    assert!(cadmpeg_jt::elements::parse_jt9_material_body(&invalid).is_none());
    let mut invalid = body.clone();
    invalid[75..79].copy_from_slice(&0.0_f32.to_le_bytes());
    assert!(cadmpeg_jt::elements::parse_jt9_material_body(&invalid).is_none());
    let mut invalid = body.clone();
    invalid[9..11].copy_from_slice(&0x0001_u16.to_le_bytes());
    assert!(cadmpeg_jt::elements::parse_jt9_material_body(&invalid).is_none());
    body.pop();
    assert!(cadmpeg_jt::elements::parse_jt9_material_body(&body).is_none());
}

#[test]
fn display_jt_material_accumulation_respects_inhibit_final_and_force() {
    let material = |diffuse, state_flags, field_inhibit_flags| DisplayJtMaterialAttribute {
        id: "material".into(),
        element: "element".into(),
        object_id: 1,
        state_flags,
        field_inhibit_flags,
        version: cadmpeg_jt::elements::JtMaterialVersion::try_from((2, Some(0.0))).unwrap(),
        data_flags: 0,
        ambient: super::jt_rgba_from_wire([0.0, 0.0, 0.0, 1.0]).unwrap(),
        diffuse: super::jt_rgba_from_wire(diffuse).unwrap(),
        specular: super::jt_rgba_from_wire([0.0, 0.0, 0.0, 1.0]).unwrap(),
        emission: super::jt_rgba_from_wire([0.0, 0.0, 0.0, 1.0]).unwrap(),
        shininess: cadmpeg_jt::elements::JtShininess::new(1.0).unwrap(),
        source_offset: 0,
    };
    let mut path = super::DisplayJtPath {
        placement: cadmpeg_ir::transform::Transform::identity(),
        final_transform: false,
        ambient: [None; 4],
        diffuse: [None; 4],
        specular: [None; 4],
        emission: [None; 4],
        shininess: None,
        override_vertex_colors: None,
        final_material: false,
        node_path: Vec::new(),
        instance_path: Vec::new(),
    };
    super::accumulate_display_jt_material(&mut path, &material([0.1, 0.2, 0.3, 0.4], 0x01, 1 << 8));
    assert_eq!(
        path.diffuse.map(|value| value.map(UnitBinary32::get)),
        [Some(0.1), Some(0.2), Some(0.3), None]
    );
    assert!(path.final_material);

    super::accumulate_display_jt_material(&mut path, &material([0.5, 0.6, 0.7, 0.8], 0, 0));
    assert_eq!(
        path.diffuse.map(|value| value.map(UnitBinary32::get)),
        [Some(0.1), Some(0.2), Some(0.3), None]
    );

    super::accumulate_display_jt_material(&mut path, &material([0.5, 0.6, 0.7, 0.8], 0x02, 1 << 7));
    assert_eq!(
        path.diffuse.map(|value| value.map(UnitBinary32::get)),
        [Some(0.1), Some(0.2), Some(0.3), Some(0.8)]
    );
    assert_eq!(
        super::display_jt_path_color(&path),
        Some(
            Color::new(
                f64::from(0.1_f32),
                f64::from(0.2_f32),
                f64::from(0.3_f32),
                f64::from(0.8_f32)
            )
            .expect("valid color")
        )
    );

    super::accumulate_display_jt_material(&mut path, &material([1.0; 4], 0x06, 0));
    assert_eq!(
        path.diffuse.map(|value| value.map(UnitBinary32::get)),
        [Some(0.1), Some(0.2), Some(0.3), Some(0.8)]
    );

    let mut full = material([0.2, 0.3, 0.4, 1.0], 0, 0);
    full.version = cadmpeg_jt::elements::JtMaterialVersion::try_from((1, None)).unwrap();
    full.ambient = super::jt_rgba_from_wire([0.1, 0.2, 0.3, 1.0]).unwrap();
    full.specular = super::jt_rgba_from_wire([0.5, 0.6, 0.7, 1.0]).unwrap();
    full.emission = super::jt_rgba_from_wire([0.2, 0.0, 0.1, 1.0]).unwrap();
    full.shininess = cadmpeg_jt::elements::JtShininess::new(32.0).unwrap();
    let mut non_diffuse_path = super::DisplayJtPath {
        placement: cadmpeg_ir::transform::Transform::identity(),
        final_transform: false,
        ambient: [None; 4],
        diffuse: [None; 4],
        specular: [None; 4],
        emission: [None; 4],
        shininess: None,
        override_vertex_colors: None,
        final_material: false,
        node_path: Vec::new(),
        instance_path: Vec::new(),
    };
    super::accumulate_display_jt_material(&mut non_diffuse_path, &full);
    let properties = super::display_jt_path_properties(&non_diffuse_path);
    assert_eq!(
        properties.get("ambient.r").map(|v| v.get()),
        Some(f64::from(0.1_f32))
    );
    assert_eq!(
        properties.get("specular.g").map(|v| v.get()),
        Some(f64::from(0.6_f32))
    );
    assert_eq!(
        properties.get("emission.b").map(|v| v.get()),
        Some(f64::from(0.1_f32))
    );
    assert_eq!(properties.get("shininess").map(|v| v.get()), Some(32.0));

    let mut v2 = full.clone();
    v2.version = cadmpeg_jt::elements::JtMaterialVersion::try_from((2, Some(0.5))).unwrap();
    let mut v2_path = super::DisplayJtPath {
        placement: cadmpeg_ir::transform::Transform::identity(),
        final_transform: false,
        ambient: [None; 4],
        diffuse: [None; 4],
        specular: [None; 4],
        emission: [None; 4],
        shininess: None,
        override_vertex_colors: None,
        final_material: false,
        node_path: Vec::new(),
        instance_path: Vec::new(),
    };
    super::accumulate_display_jt_material(&mut v2_path, &v2);
    assert!(super::display_jt_path_properties(&v2_path).is_empty());
}

#[test]
fn jt9_topology_packets_retain_decoded_primal_values() {
    use super::{display_jt_topology_packet_sequences, DisplayJtShapeLodElement};

    let mut representation = vec![0; 24 * 4];
    push_fields(
        &mut representation,
        "u32:0x12345678 u64:10 18 0d 10 08 u32:0",
    );

    let mut body = Vec::new();
    push_fields(&mut body, "u16:1 u16:1 u64:10 u16:1 u32:7 u16:1");
    body.extend_from_slice(&representation);
    let source_offset = 64_u64;
    let mut data = vec![
        0;
        cadmpeg_core::decode::index_from_u64(source_offset)
            .expect("fixture offset fits usize")
            + 25
    ];
    data.extend_from_slice(&body);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = crate::container::Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(1),
        entries: vec![crate::container::DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: crate::container::Region::Header,
            body: crate::container::DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let elements = [DisplayJtShapeLodElement {
        id: "shape-lod".into(),
        segment: "segment".into(),
        ordinal: 0,
        object_type_id: [
            0xab, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb,
            0x59, 0x97,
        ]
        .into(),
        object_id: 1,
        object_base_type: crate::native::ConstU8,
        body_byte_len: u32::try_from(body.len()).expect("fixture value fits u32"),
        body_sha256: Sha256Digest::digest(&[]),
        source_offset,
    }];

    let sequences = crate::test_support::with_decode_context(|ctx| {
        display_jt_topology_packet_sequences(
            ctx,
            &cadmpeg_jt::packets::ArithmeticWorkBound::default(),
            &container,
            &elements,
            &[],
            &mut super::DisplayJtUnreadReasons::default(),
        )
        .expect("compute the display JT topology packet sequences")
    })
    .sequences;
    assert_eq!(sequences.len(), 1);
    assert_eq!(sequences[0].packets.len(), 24);
    assert!(sequences[0]
        .packets
        .iter()
        .all(|packet| packet.values == Some(Vec::new())));
}

#[test]
fn display_jt_lane_above_the_arithmetic_work_bound_reports_its_loss() {
    use crate::test_support::test_streams::{
        display_jt_shape_lod_stream_with_representation, jt_arithmetic_packet_above_the_work_bound,
        partition_stream,
    };

    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            crate::test_support::test_bytes::zlib_compress(&partition_stream()),
        ),
        (
            "/Root/UG_PART/DisplayJT",
            display_jt_shape_lod_stream_with_representation(
                &jt_arithmetic_packet_above_the_work_bound(),
            ),
        ),
    ]);
    let result = decode_prt(file);

    let namespace = result.ir().native.namespace_any("nx").expect("NX records");
    assert!(!namespace.arenas()["display_jt_shape_lod_elements"].is_empty());
    assert!(namespace
        .arenas()
        .get("display_jt_initial_face_degree_symbols")
        .is_none_or(Vec::is_empty));
    let bounded = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::NxLossCode::DisplayJtArithmeticLaneBounded.kind())
        .count();
    assert_eq!(bounded, 1);
}

#[test]
fn element_coordinates_follow_only_the_first_header_of_each_element() {
    let header = |id: &str, element: &str| super::DisplayJtVertexCoordinateArrayHeader {
        id: id.into(),
        element: element.into(),
        unique_vertex_count: 0,
        component_count: 3,
        component_ranges: [super::QuantizedRange::ZERO; 3],
        component_quantization_bits: [0; 3].into(),
        compressed_components_byte_len: 0,
        compressed_components_sha256: "00".repeat(32).try_into().unwrap(),
        source_offset: 0,
    };
    let coordinates = |id: &str, header: &str| super::DisplayJtVertexCoordinates {
        id: id.into(),
        header: header.into(),
        points_m: Vec::new(),
        coordinate_hash: 0,
        byte_len: 0,
        source_offset: 0,
    };
    let headers = [
        header("header#0", "element#0"),
        header("header#1", "element#0"),
        header("header#2", "element#1"),
        header("header#3", "element#1"),
    ];
    let arrays = [
        coordinates("coordinates#0", "header#1"),
        coordinates("coordinates#1", "header#2"),
        coordinates("coordinates#2", "header#2"),
        coordinates("coordinates#3", "header#3"),
    ];

    let by_element = super::element_coordinates(&headers, &arrays);

    assert_eq!(by_element.len(), 1);
    assert_eq!(by_element["element#1"].id, "coordinates#1");
}

fn display_jt_document_with_segments(
    version: &str,
    byte_order: u8,
    segments: &[(&[u8], u32)],
) -> Vec<u8> {
    let mut data = Vec::new();
    push_fields(&mut data, "u32:9 u32:1 u32:0");
    data.extend_from_slice(&100_u32.to_le_bytes());
    data.extend_from_slice(&0_u32.to_le_bytes());
    data.extend_from_slice(&28_u32.to_le_bytes());
    data.extend_from_slice(&[0; 4]);
    let mut banner = [b' '; 80];
    banner[..version.len()].copy_from_slice(version.as_bytes());
    data.extend_from_slice(&banner);
    data.push(byte_order);
    data.extend_from_slice(&0_u32.to_le_bytes());
    data.extend_from_slice(&105_u32.to_le_bytes());
    data.extend_from_slice(&[1; 16]);

    let count = u32::try_from(segments.len()).expect("fixture count fits u32");
    data.extend_from_slice(&count.to_le_bytes());
    let mut offset = 109_u32 + count * 28;
    for (idx, (segment, segment_type)) in segments.iter().enumerate() {
        let mut id = [2_u8; 16];
        id[0] = u8::try_from(idx).expect("fixture index fits u8");
        data.extend_from_slice(&id);
        data.extend_from_slice(&offset.to_le_bytes());
        let len = u32::try_from(segment.len()).expect("fixture segment fits u32");
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(&segment_type.to_be_bytes());
        offset += len;
    }
    for (segment, _) in segments {
        data.extend_from_slice(segment);
    }
    data
}

fn framed_jt_segment(
    id_byte: u8,
    segment_type: u32,
    flag: u32,
    algorithm: u8,
    body: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    let body_len = u32::try_from(body.len()).expect("fixture body fits u32");
    let mut payload = Vec::new();
    payload.extend_from_slice(&flag.to_le_bytes());
    payload.extend_from_slice(&(body_len + 1).to_le_bytes());
    payload.push(algorithm);
    payload.extend_from_slice(body);

    let mut id = [2_u8; 16];
    id[0] = id_byte;
    let mut segment = Vec::new();
    segment.extend_from_slice(&id);
    segment.extend_from_slice(&segment_type.to_le_bytes());
    segment
        .extend_from_slice(&(24 + u32::try_from(payload.len()).expect("fits u32")).to_le_bytes());
    segment.extend_from_slice(&payload);
    (segment, payload)
}

#[test]
fn display_jt_version_10_5_emits_one_unread_loss() {
    let mut jt = crate::test_support::test_streams::display_jt_basic_stream();
    jt[28..42].copy_from_slice(b"Version 10.5 J");
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            zlib_compress(&crate::test_support::test_streams::partition_stream()),
        ),
        ("/Root/UG_PART/DisplayJT", jt),
    ]);
    let result = decode_prt(file);
    let unread: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::NxLossCode::DisplayJtUnread.kind())
        .collect();
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert!(
        unread[0].message.contains("version 10.5"),
        "{}",
        unread[0].message
    );
}

#[test]
fn display_jt_big_endian_emits_one_unread_loss() {
    let mut jt = crate::test_support::test_streams::display_jt_basic_stream();
    jt[108] = 1;
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            zlib_compress(&crate::test_support::test_streams::partition_stream()),
        ),
        ("/Root/UG_PART/DisplayJT", jt),
    ]);
    let result = decode_prt(file);
    let unread: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::NxLossCode::DisplayJtUnread.kind())
        .collect();
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert!(
        unread[0].message.contains("byte order 1"),
        "{}",
        unread[0].message
    );
}

#[test]
fn display_jt_unsupported_compression_keeps_segment_and_decodes_siblings() {
    let mut inflated = Vec::new();
    inflated.extend_from_slice(&24_u32.to_le_bytes());
    inflated.extend_from_slice(&[3; 16]);
    inflated.push(1);
    push_fields(&mut inflated, "u32:5 09 08 07 u32:16 ff*16 06 05");
    let (seg_ok, _) = framed_jt_segment(0, 1, 2, 2, &zlib_compress_at_level(&inflated, 1));
    let (seg_bad, seg_bad_payload) = framed_jt_segment(1, 31, 2, 3, &[0xde, 0xad, 0xbe, 0xef]);
    let jt =
        display_jt_document_with_segments("Version 9.4 JT", 0, &[(&seg_ok, 1), (&seg_bad, 31)]);
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            zlib_compress(&crate::test_support::test_streams::partition_stream()),
        ),
        ("/Root/UG_PART/DisplayJT", jt),
    ]);
    let result = decode_prt(file);

    let unread: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::NxLossCode::DisplayJtUnread.kind())
        .collect();
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert!(
        unread[0].message.contains("compression algorithm 3"),
        "{}",
        unread[0].message
    );

    let namespace = result.ir().native.namespace_any("nx").expect("NX records");
    let segments = &namespace.arenas()["display_jt_segments"];
    assert_eq!(segments.len(), 2);
    let seg0 = json::to_value(&segments[0]).unwrap();
    let seg1 = json::to_value(&segments[1]).unwrap();
    assert!(seg0
        .get("compression")
        .is_some_and(|value| !value.is_null()));
    assert_eq!(seg1["segment_type"], 31);
    assert_eq!(
        seg1["payload_sha256"],
        cadmpeg_ir::hash::sha256_hex(&seg_bad_payload)
    );
    assert!(seg1
        .get("compression")
        .is_none_or(serde_json::Value::is_null));
    assert_eq!(
        namespace.arenas()["display_jt_compressed_elements"].len(),
        1
    );
    assert_eq!(
        namespace.arenas()["display_jt_compressed_element_sequences"].len(),
        1
    );
}

#[test]
fn display_jt_multiple_unread_reasons_charge_once_per_document() {
    let mut inflated = Vec::new();
    inflated.extend_from_slice(&24_u32.to_le_bytes());
    inflated.extend_from_slice(&[3; 16]);
    inflated.push(1);
    push_fields(&mut inflated, "u32:5 09 08 07 u32:16 ff*16 06 05");
    let (seg_ok, _) = framed_jt_segment(0, 1, 2, 2, &zlib_compress_at_level(&inflated, 1));
    let (seg_bad_a, _) = framed_jt_segment(1, 1, 2, 3, &[1, 2, 3]);
    let (seg_bad_b, _) = framed_jt_segment(2, 31, 3, 3, &[4, 5, 6]);
    let jt = display_jt_document_with_segments(
        "Version 8.1 JT",
        0,
        &[(&seg_ok, 1), (&seg_bad_a, 1), (&seg_bad_b, 31)],
    );
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            zlib_compress(&crate::test_support::test_streams::partition_stream()),
        ),
        ("/Root/UG_PART/DisplayJT", jt),
    ]);
    let result = decode_prt(file);

    let unread: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::NxLossCode::DisplayJtUnread.kind())
        .collect();
    assert_eq!(unread.len(), 1);
    assert!(
        unread[0].message.contains("version 8.1"),
        "{}",
        unread[0].message
    );
    assert!(
        unread[0].message.contains("compression algorithm 3"),
        "{}",
        unread[0].message
    );

    let namespace = result.ir().native.namespace_any("nx").expect("NX records");
    assert_eq!(namespace.arenas()["display_jt_segments"].len(), 3);
    assert_eq!(
        namespace.arenas()["display_jt_compressed_elements"].len(),
        1
    );
}

#[test]
fn display_jt_uninflated_sibling_does_not_drop_valid_scene_records() {
    let mut string_body = Vec::new();
    string_body.extend_from_slice(&[1, 0, 0, 0, 0, 0x40, 1, 0]);
    string_body.extend_from_slice(&1_u32.to_le_bytes());
    string_body.extend_from_slice(&(u16::from(b'A')).to_le_bytes());
    let mut str_inflated = Vec::new();
    let elem_len = 16 + 1 + 4 + u32::try_from(string_body.len()).expect("fits u32");
    str_inflated.extend_from_slice(&elem_len.to_le_bytes());
    str_inflated.extend_from_slice(&cadmpeg_jt::elements::STRING_PROPERTY_ATOM_TYPE);
    str_inflated.push(5);
    str_inflated.extend_from_slice(&7_u32.to_le_bytes());
    str_inflated.extend_from_slice(&string_body);
    str_inflated.extend_from_slice(&16_u32.to_le_bytes());
    str_inflated.extend_from_slice(&[0xff; 16]);

    let mut base_body = Vec::new();
    base_body.extend_from_slice(&1_u16.to_le_bytes());
    base_body.extend_from_slice(&0_u32.to_le_bytes());
    base_body.extend_from_slice(&0_u32.to_le_bytes());
    let mut base_inflated = Vec::new();
    let base_elem_len = 16 + 1 + 4 + u32::try_from(base_body.len()).expect("fits u32");
    base_inflated.extend_from_slice(&base_elem_len.to_le_bytes());
    base_inflated.extend_from_slice(&[3; 16]);
    base_inflated.push(0);
    base_inflated.extend_from_slice(&9_u32.to_le_bytes());
    base_inflated.extend_from_slice(&base_body);
    base_inflated.extend_from_slice(&16_u32.to_le_bytes());
    base_inflated.extend_from_slice(&[0xff; 16]);

    let (seg_bad_scene, _) = framed_jt_segment(0, 1, 2, 3, &[1, 2, 3]);
    let (seg_ok_scene, _) =
        framed_jt_segment(1, 1, 2, 2, &zlib_compress_at_level(&base_inflated, 1));
    let (seg_bad_str, _) = framed_jt_segment(2, 31, 2, 3, &[4, 5, 6]);
    let (seg_ok_str, _) = framed_jt_segment(3, 31, 2, 2, &zlib_compress_at_level(&str_inflated, 1));
    let jt = display_jt_document_with_segments(
        "Version 9.4 JT",
        0,
        &[
            (&seg_bad_scene, 1),
            (&seg_ok_scene, 1),
            (&seg_bad_str, 31),
            (&seg_ok_str, 31),
        ],
    );
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            zlib_compress(&crate::test_support::test_streams::partition_stream()),
        ),
        ("/Root/UG_PART/DisplayJT", jt),
    ]);
    let result = decode_prt(file);
    let namespace = result.ir().native.namespace_any("nx").expect("NX records");
    assert_eq!(namespace.arenas()["display_jt_segments"].len(), 4);
    assert_eq!(namespace.arenas()["display_jt_base_node_data"].len(), 1);
    assert_eq!(
        namespace.arenas()["display_jt_string_property_atoms"].len(),
        1
    );
}

#[test]
fn jt9_topology_packets_skip_single_bad_element_and_keep_valid_sibling() {
    use super::{display_jt_topology_packet_sequences, DisplayJtShapeLodElement};

    let build_element_body = |component_count: u8| {
        let mut representation = vec![0; 24 * 4];
        push_fields(
            &mut representation,
            "u32:0x12345678 u64:10 18 0d 10 08 u32:1 u32:1",
        );
        // Unique vertex count = 1, component_count, 3 * (min f32, max f32, bits u8)
        representation.extend_from_slice(&1_u32.to_le_bytes());
        representation.push(component_count);
        for _ in 0..3 {
            representation.extend_from_slice(&0.0_f32.to_le_bytes());
            representation.extend_from_slice(&1.0_f32.to_le_bytes());
            representation.push(0x18);
        }
        let mut body = Vec::new();
        push_fields(&mut body, "u16:1 u16:1 u64:10 u16:1 u32:7 u16:1");
        body.extend_from_slice(&representation);
        body
    };
    let good_body = build_element_body(3);
    let bad_body = build_element_body(2);
    let mut data = vec![0; 64 + 25];
    data.extend_from_slice(&good_body);
    let bad_offset = cadmpeg_core::decode::u64_from_index(data.len() - 25);
    data.extend_from_slice(&[0; 25]);
    data.extend_from_slice(&bad_body);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = crate::container::Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(1),
        entries: vec![crate::container::DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: crate::container::Region::Header,
            body: crate::container::DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let shape_type = [
        0xab, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59,
        0x97,
    ];
    let elements = [
        DisplayJtShapeLodElement {
            id: "good-lod".into(),
            segment: "segment".into(),
            ordinal: 0,
            object_type_id: shape_type.into(),
            object_id: 1,
            object_base_type: crate::native::ConstU8,
            body_byte_len: u32::try_from(good_body.len()).unwrap(),
            body_sha256: Sha256Digest::digest(&[]),
            source_offset: 64,
        },
        DisplayJtShapeLodElement {
            id: "bad-lod".into(),
            segment: "segment".into(),
            ordinal: 1,
            object_type_id: shape_type.into(),
            object_id: 2,
            object_base_type: crate::native::ConstU8,
            body_byte_len: u32::try_from(bad_body.len()).unwrap(),
            body_sha256: Sha256Digest::digest(&[]),
            source_offset: bad_offset,
        },
    ];
    let mut unread = super::DisplayJtUnreadReasons::default();
    let arrays = crate::test_support::with_decode_context(|ctx| {
        display_jt_topology_packet_sequences(
            ctx,
            &cadmpeg_jt::packets::ArithmeticWorkBound::default(),
            &container,
            &elements,
            &[],
            &mut unread,
        )
        .expect("compute display JT topology packet sequences")
    });
    assert_eq!(arrays.sequences.len(), 1);
    assert_eq!(arrays.sequences[0].element, "good-lod");
    assert_eq!(unread.losses().len(), 1);
}

mod high_degree_masks;
mod scene_admission;
