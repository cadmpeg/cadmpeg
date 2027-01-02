// SPDX-License-Identifier: Apache-2.0
//! Compatibility tests for trailing OCCT root terminators and 9-byte binary roots.

use crate::{parse_binary, parse_text, TextOrientation};

#[test]
fn parses_text_root_with_trailing_zero_terminator() {
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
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
0
";
    let (set, _) = parse_text(brep).expect("trailing zero root terminator parses");
    assert_eq!(set.roots.len(), 1);
    assert_eq!(set.roots[0].shape, 1);
    assert_eq!(set.roots[0].orientation, TextOrientation::Forward);
}

#[test]
fn parses_text_root_with_trailing_nul_padding() {
    let brep = b"CASCADE Topology V3, (c) Open Cascade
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

+1 0 \0\0";
    let (set, _) = parse_text(brep).expect("trailing NUL padding after root parses");
    assert_eq!(set.roots.len(), 1);
}

#[test]
fn rejects_non_nul_trailing_garbage_after_zero_terminator() {
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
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
0
garbage
";
    let err = parse_text(brep).expect_err("garbage after root terminator must fail");
    assert!(matches!(err, cadmpeg_core::CodecError::Malformed(_)));
}

#[test]
fn parses_binary_v3_with_nine_byte_root_record() {
    let mut brep = b"\nOpen CASCADE Topology V3 (c)\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\n".to_vec();
    brep.push(0); // compound (SHAPE_KINDS[0])
    brep.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    brep.push(b'*');
    // 9-byte root: orientation u8 (0 = Forward), from-last shape i32 (1), location i32 (0).
    brep.push(0);
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    let (set, _) = parse_binary(&brep).expect("9-byte binary root record parses");
    assert_eq!(set.roots.len(), 1);
    assert_eq!(set.roots[0].shape, 1);
    assert_eq!(set.roots[0].orientation, TextOrientation::Forward);
}
