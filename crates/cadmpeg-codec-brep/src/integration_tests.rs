// SPDX-License-Identifier: Apache-2.0
//! Integration tests for standalone Open CASCADE `BRep` inspection and decode.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::{Codec, Confidence, ContainerKind, DecodeFailure, DecodeOptions};

use crate::BrepCodec;

const TEXT_V1_VERTEX: &[u8] = b"DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 1
Ve
1e-07
1 2 3
0 0

0101001
*

+1 0 
";

const TEXT_V1_EMPTY_COMPOUND: &[u8] = b"DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 1
Co

1100000
*

+1 0 
";

const TEXT_V1_NO_ROOT: &[u8] = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 0
";

const TEXT_V3_PLANAR_FACE: &[u8] = b"DBRep_DrawableShape

CASCADE Topology V3, (c) Open Cascade
Locations 0
Curve2ds 4
1 0 0 1 0
1 0 0 0 1
1 0 1 1 0
1 1 0 0 1
Curves 4
1 0 0 0 1 0 0
1 0 0 0 0 1 0
1 0 1 0 1 0 0
1 1 0 0 0 1 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 10
Ve
1e-07
0 0 0
0 0
0101001
*
Ve
1e-07
1 0 0
0 0
0101001
*
Ve
1e-07
0 1 0
0 0
0101001
*
Ve
1e-07
1 1 0
0 0
0101001
*
Ed
1e-07 1 1 0
1 1 0 0 1
2 1 1 0 0 1
0
0101000
+10 0 -9 0 *
Ed
1e-07 1 1 0
1 2 0 0 1
2 2 1 0 0 1
0
0101000
+10 0 -8 0 *
Ed
1e-07 1 1 0
1 3 0 0 1
2 3 1 0 0 1
0
0101000
+8 0 -7 0 *
Ed
1e-07 1 1 0
1 4 0 0 1
2 4 1 0 0 1
0
0101000
+9 0 -7 0 *
Wi
0101100
+6 0 +3 0 -4 0 -5 0 *
Fa
1 1e-07 1 0
0101000
+2 0 *

+1 0 
";

fn binary_v3_single_face() -> Vec<u8> {
    let mut brep = b"\nOpen CASCADE Topology V3 (c)\nLocations 0\nCurve2ds 0\nCurves 1\n".to_vec();
    brep.push(1);
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    brep.extend_from_slice(b"Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n");
    brep.push(1);
    for value in [
        0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
    ] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    brep.extend_from_slice(b"Triangulations 1\n");
    brep.extend_from_slice(&3_i32.to_le_bytes());
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.push(0);
    for value in [0.01_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    for node in [1_i32, 2, 3] {
        brep.extend_from_slice(&node.to_le_bytes());
    }
    brep.extend_from_slice(b"TShapes 1\n");
    brep.push(4);
    brep.push(0);
    brep.extend_from_slice(&0.001_f64.to_le_bytes());
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    brep.push(2);
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0]);
    brep.push(b'*');
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    brep
}

#[test]
fn inspects_text_v3_and_binary_v3_streams() {
    let codec = BrepCodec;
    let text_summary = codec
        .inspect(
            &mut Cursor::new(TEXT_V3_PLANAR_FACE),
            &InspectOptions::default(),
        )
        .expect("inspect text v3");
    assert_eq!(text_summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        text_summary
            .dialects()
            .map(|d| d.primary().dialect().as_str()),
        Some("brep:text-v3")
    );
    assert_eq!(text_summary.entries.len(), 1);
    let attrs = &text_summary.entries[0].attributes;
    assert_eq!(attrs.get("form").map(String::as_str), Some("text"));
    assert_eq!(attrs.get("topology_version").map(String::as_str), Some("3"));
    assert_eq!(attrs.get("surfaces").map(String::as_str), Some("1"));
    assert_eq!(attrs.get("curves").map(String::as_str), Some("4"));
    assert_eq!(attrs.get("tshapes").map(String::as_str), Some("10"));

    let bin = binary_v3_single_face();
    let bin_summary = codec
        .inspect(&mut Cursor::new(&bin), &InspectOptions::default())
        .expect("inspect binary v3");
    assert_eq!(bin_summary.container_kind, ContainerKind::Binary);
    assert_eq!(
        bin_summary
            .dialects()
            .map(|d| d.primary().dialect().as_str()),
        Some("brep:binary-v3")
    );
    assert_eq!(
        bin_summary.entries[0]
            .attributes
            .get("triangulations")
            .map(String::as_str),
        Some("1")
    );
}

#[test]
fn decodes_text_v3_planar_face_and_is_deterministic() {
    let codec = BrepCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let first = codec
        .decode(&mut Cursor::new(TEXT_V3_PLANAR_FACE), &options)
        .expect("first decode");
    let second = codec
        .decode(&mut Cursor::new(TEXT_V3_PLANAR_FACE), &options)
        .expect("second decode");

    assert_eq!(first.ir().geometry.faces.len(), 1);
    assert_eq!(first.ir().geometry.loops.len(), 1);
    assert_eq!(first.ir().geometry.coedges.len(), 4);
    assert_eq!(first.ir().geometry.edges.len(), 4);
    assert_eq!(first.ir().geometry.vertices.len(), 4);
    assert_eq!(first.ir().geometry.surfaces.len(), 1);
    assert_eq!(first.ir().model.product_definitions.len(), 1);
    assert_eq!(
        first.ir().model.product_definitions[0].bodies.len(),
        first.ir().geometry.bodies.len()
    );
    assert!(first
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "brep/document.units-assumed"));
    assert_eq!(first.ir(), second.ir());
    assert_eq!(first.report().losses, second.report().losses);
}

#[test]
fn decodes_binary_v3_face_with_triangulation() {
    let codec = BrepCodec;
    let bin = binary_v3_single_face();
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let decoded = codec
        .decode(&mut Cursor::new(&bin), &options)
        .expect("decode binary v3");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|s| s.dialects())
            .map(|d| d.primary().dialect().as_str()),
        Some("brep:binary-v3")
    );
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "brep/document.units-assumed"));
}

#[test]
fn decodes_empty_and_no_root_streams_with_document_empty_loss() {
    let codec = BrepCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let no_root = codec
        .decode(&mut Cursor::new(TEXT_V1_NO_ROOT), &options)
        .expect("decode no root");
    assert!(no_root
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "brep/document.empty"));

    let empty_compound = codec
        .decode(&mut Cursor::new(TEXT_V1_EMPTY_COMPOUND), &options)
        .expect("decode empty compound");
    assert!(empty_compound.ir().geometry.bodies.is_empty());

    let vertex = codec
        .decode(&mut Cursor::new(TEXT_V1_VERTEX), &options)
        .expect("decode vertex");
    assert_eq!(vertex.ir().geometry.vertices.len(), 1);
}

#[test]
fn container_only_skips_topology_transfer_and_non_brep_returns_wrong_format() {
    let codec = BrepCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let decoded = codec
        .decode(&mut Cursor::new(TEXT_V3_PLANAR_FACE), &options)
        .expect("container-only decode");
    assert!(decoded.ir().geometry.faces.is_empty());
    assert!(decoded.report().losses.is_empty());

    let err = codec
        .inspect(
            &mut Cursor::new(b"ISO-10303-21;\n"),
            &InspectOptions::default(),
        )
        .expect_err("non-brep inspect must fail");
    assert!(matches!(err, CodecError::WrongFormat(_)));

    let err = codec
        .decode(&mut Cursor::new(b"ISO-10303-21;\n"), &options)
        .expect_err("non-brep decode must fail");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        TEXT_V3_PLANAR_FACE,
        &arena,
        &DecodePolicy::default(),
    )
    .expect("context");
    assert_eq!(codec.detect(&ctx, root).expect("detect"), Confidence::High);
    ctx.finish_session().expect("session");
}

#[test]
fn corrupt_payload_preserves_header_metadata_and_gives_up_part() {
    let corrupt = b"CASCADE Topology V3, (c) Open Cascade\nLocations 5\ngarbage\n";
    let decoded = BrepCodec
        .decode(&mut Cursor::new(corrupt), &DecodeOptions::default())
        .expect("corrupt payload after valid header degrades cleanly");
    let attrs = &decoded
        .ir()
        .source
        .as_ref()
        .expect("source meta")
        .attributes;
    assert_eq!(attrs.get("brep.form").map(String::as_str), Some("text"));
    assert_eq!(
        attrs.get("brep.topology_version").map(String::as_str),
        Some("3")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn session_scoped_limit_propagates_out_of_brep_decode() {
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: cadmpeg_core::decode::ResourceLimits {
                max_input_bytes: 0,
                ..cadmpeg_core::decode::ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let err = BrepCodec
        .decode(&mut Cursor::new(TEXT_V3_PLANAR_FACE), &options)
        .expect_err("Session-scoped limit must propagate");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == cadmpeg_core::decode::LimitScope::Session
    ));
}

#[test]
fn part_scoped_recursion_limit_does_not_fuse_brep_decode() {
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: cadmpeg_core::decode::ResourceLimits {
                max_recursion_depth: 0,
                ..cadmpeg_core::decode::ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let decoded = BrepCodec
        .decode(&mut Cursor::new(TEXT_V3_PLANAR_FACE), &options)
        .expect("Part-scoped recursion limit degrades to undecoded part");
    let attrs = &decoded
        .ir()
        .source
        .as_ref()
        .expect("source meta")
        .attributes;
    assert_eq!(attrs.get("brep.form").map(String::as_str), Some("text"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()));
}
