// SPDX-License-Identifier: Apache-2.0
use super::{
    buffer, chunk, compressed_mesh, decode_record, mesh_with_vertex_buffer_method,
    v5_double_userdata_descriptor, with_expand_policy,
};
use crate::chunks::{ArchiveVersion, BoundedReader};
use crate::decode::with_expand_bytes;
use crate::geometry_error::GeometryError;
use crate::loss::Diagnostics;
use crate::mesh::{read_buffer, MeshBudget, MeshBufferSpec};
use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

#[test]
fn mesh_buffer_above_the_expansion_ceiling_fuses_the_session() {
    let bytes = buffer(&[0; 36], 1);
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 32;
    with_expand_policy(&bytes, policy, |expand| {
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).unwrap();
        let error = read_buffer(
            expand,
            &mut reader,
            MeshBufferSpec {
                expected: 36,
                name: "vertices",
            },
            &mut Diagnostics::new(),
            &mut MeshBudget::new(),
            ArchiveVersion::V5,
        )
        .unwrap_err();
        let GeometryError::Codec(CodecError::ResourceLimit(limit)) = error else {
            panic!("expected unchanged codec resource refusal");
        };
        assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
        assert_eq!(limit.limit, 32);
        assert_eq!(limit.used + limit.additional, 36);
        assert_eq!(expand.ctx().resource_refusal(), Some(limit));
    });
}

#[test]
fn mesh_expansion_refusal_isolates_mesh_and_keeps_other_geometry() {
    let mesh = mesh_with_vertex_buffer_method(1);
    let bytes = crate::test_support::test_archive::archive(&[
        crate::test_support::test_archive::object_record(
            0x20,
            crate::mesh::ON_MESH.to_wire(),
            &mesh,
        ),
        crate::test_support::test_archive::object_record(
            1,
            crate::test_support::test_dump::POINT_CLASS,
            &crate::test_support::test_dump::point_payload([2.0, 3.0, 4.0]),
        ),
    ]);
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 32;
    let decoded = cadmpeg_test_support::decode::full(&crate::RhinoCodec, &bytes, &policy)
        .expect("per-expand refusal on one mesh isolates that object");
    assert_eq!(decoded.ir().geometry.points.len(), 1);
    assert!(decoded.ir().model.tessellations.is_empty());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::unknown::part::Cause::Undecoded.kind()),
        "expected decode/record.undecoded loss: {:?}",
        decoded.report().losses
    );
}

#[test]
fn mesh_total_decompression_refusal_still_fuses_the_session() {
    let mesh = mesh_with_vertex_buffer_method(1);
    let bytes = crate::test_support::test_archive::archive(&[
        crate::test_support::test_archive::object_record(
            0x20,
            crate::mesh::ON_MESH.to_wire(),
            &mesh,
        ),
        crate::test_support::test_archive::object_record(
            1,
            crate::test_support::test_dump::POINT_CLASS,
            &crate::test_support::test_dump::point_payload([2.0, 3.0, 4.0]),
        ),
    ]);
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = 32;
    let result = cadmpeg_test_support::decode::full(&crate::RhinoCodec, &bytes, &policy);
    assert!(matches!(
        result,
        Err(cadmpeg_ir::codec::DecodeFailure::Codec(
            CodecError::ResourceLimit(limit)
        )) if limit.dimension == ResourceDimension::DecompressedBytes
            && limit.scope == cadmpeg_core::decode::LimitScope::Session
    ));
}

#[test]
fn document_mesh_cap_fails_the_buffer_before_copy_and_preserves_usage() {
    let bytes = buffer(&[1, 2, 3, 4], 0);
    with_expand_bytes(&bytes, |expand| {
        let mut budget = MeshBudget::with_limit(7);
        let mut first = BoundedReader::new(&bytes, 0, bytes.len()).unwrap();
        read_buffer(
            expand,
            &mut first,
            MeshBufferSpec {
                expected: 4,
                name: "first",
            },
            &mut Diagnostics::new(),
            &mut budget,
            ArchiveVersion::V5,
        )
        .unwrap();
        assert_eq!(budget.used(), 4);
        let mut second = BoundedReader::new(&bytes, 0, bytes.len()).unwrap();
        let error = read_buffer(
            expand,
            &mut second,
            MeshBufferSpec {
                expected: 4,
                name: "second",
            },
            &mut Diagnostics::new(),
            &mut budget,
            ArchiveVersion::V5,
        )
        .unwrap_err();
        assert!(matches!(error, GeometryError::Malformed(_)));
        assert!(error
            .to_string()
            .contains("document mesh buffer budget exceeded (MAX_DOCUMENT_BUFFER_OUTPUT)"));
        assert_eq!(expand.ctx().resource_refusal(), None);
        assert_eq!(budget.used(), 4);
        assert_eq!(second.position(), 4);
    });
}

#[test]
fn independent_mesh_channels_each_use_the_per_expansion_ceiling() {
    for method in [0, 1] {
        let mut bytes = buffer(&[1; 12], method);
        bytes.extend(buffer(&[2; 12], method));
        let mut policy = DecodePolicy::service();
        policy.limits.max_decompressed_bytes_per_expand = 16;
        with_expand_policy(&bytes, policy, |expand| {
            let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).unwrap();
            let mut budget = MeshBudget::new();
            for value in [1_u8, 2] {
                let result = read_buffer(
                    expand,
                    &mut reader,
                    MeshBufferSpec {
                        expected: 12,
                        name: "channel",
                    },
                    &mut Diagnostics::new(),
                    &mut budget,
                    ArchiveVersion::V5,
                )
                .unwrap()
                .unwrap();
                assert_eq!(result.as_ref(), [value; 12]);
            }
            assert_eq!(budget.used(), 24);
            assert_eq!(reader.remaining(), 0);
            assert!(expand.ctx().resource_refusal().is_none());
        });
    }
}

#[test]
fn truncated_v5_double_userdata_retains_valid_float_mesh() {
    let mut bytes = compressed_mesh();
    let payload_end = bytes.len();
    let mut body = Vec::new();
    for value in [1_u32, 0, 3, 3, 0, 0, 100_000] {
        body.extend(value.to_le_bytes());
    }
    bytes.extend(chunk(&body));
    let descriptor = v5_double_userdata_descriptor(payload_end..bytes.len());
    let mesh = decode_record(
        &bytes,
        payload_end,
        ArchiveVersion::V5,
        "synthetic:test:tessellation#truncated-double",
        std::slice::from_ref(&descriptor),
    )
    .unwrap();
    assert_eq!(mesh.tessellation.vertices().len(), 3);
    assert!(mesh.warnings.iter().any(|warning| warning
        .contains("V5 mesh double-precision userdata")
        && warning.contains("dropped")));
}
