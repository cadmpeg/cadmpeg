// SPDX-License-Identifier: Apache-2.0
//! Text B-rep payloads for parser and decode tests.

/// A placed solid cylinder. Its shell is closed, and one internal edge lies
/// on its side face.
pub(crate) const CYLINDER: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 10
0 1 0 20
0 0 1 30
2 1 1 1 -1 0
Curve2ds 5
1 0 0 1 0
1 0 2 1 0
1 0 0 0 1
1 6.283185307179586 0 0 1
1 3.141592653589793 0.5 0 1
Curves 4
2 0 0 0 0 0 1 1 0 0 0 1 0 1
2 0 0 2 0 0 1 1 0 0 0 1 0 1
1 1 0 0 0 0 1
1 -1 0 0.5 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 3
1 0 0 0 0 0 -1 1 0 0 0 -1 0
1 0 0 2 0 0 1 1 0 0 0 1 0
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 17
Ve 0.0000001 1 0 0 0 0 1001000 *
Ve 0.0000001 1 0 2 0 0 1001000 *
Ve 0.0000001 -1 0 0.5 0 0 1001000 *
Ve 0.0000001 -1 0 1.5 0 0 1001000 *
Ed 0.0000001 1 1 0 1 1 0 0 6.283185307179586 2 1 3 0 0 6.283185307179586 0 1001000 +17 0 -17 0 *
Ed 0.0000001 1 1 0 1 2 0 0 6.283185307179586 2 2 3 0 0 6.283185307179586 0 1001000 +16 0 -16 0 *
Ed 0.0000001 1 1 0 1 3 0 0 2 3 3 4 C0 3 0 0 2 0 1001000 +17 0 -16 0 *
Ed 0.0000001 1 1 0 1 4 0 0 1 2 5 3 0 0 1 0 1001000 +15 0 -14 0 *
Wi 1001000 -13 0 *
Wi 1001000 +12 0 *
Wi 1001000 +13 0 +11 0 -12 0 -11 0 *
Wi 1001000 i10 0 *
Fa 0 0.0000001 1 0 1001000 +9 0 *
Fa 0 0.0000001 2 0 1001000 +8 0 *
Fa 0 0.0000001 3 0 1001000 +7 0 +6 2 *
Sh 1001000 +5 0 +4 0 +3 0 *
So 1001000 +2 0 *
+1 1 *";

/// A text payload whose `Polygon3D` table holds `count` empty polygons.
pub(crate) fn polygon_payload(count: usize) -> Vec<u8> {
    let mut text = format!(
        "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D {count}\n"
    );
    for _ in 0..count {
        text.push_str("0 0 0\n");
    }
    text.push_str("PolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n");
    text.into_bytes()
}
